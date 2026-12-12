use std::collections::HashMap;
use std::io::{Cursor, Read, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::crypto::{decode_base64, maybe_decrypt, parse_agile_xml};
use crate::reader::open_bytes_pure;
use crate::template::{render_template_pure, TemplateVal};

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_usize(&mut self, bound: usize) -> usize {
        if bound == 0 {
            return 0;
        }
        #[allow(
            clippy::cast_possible_truncation,
            reason = "Modulo by usize guarantees value fits in usize"
        )]
        {
            (self.next_u64() % (bound as u64)) as usize
        }
    }

    fn next_bytes(&mut self, max_len: usize) -> Vec<u8> {
        let len = self.next_usize(max_len + 1);
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            out.push((self.next_u64() & 0xFF) as u8);
        }
        out
    }

    fn mutate_bytes(&mut self, seed: &[u8]) -> Vec<u8> {
        let mut buf = seed.to_vec();
        if buf.is_empty() {
            return self.next_bytes(32);
        }
        let ops = 1 + self.next_usize(6);
        for _ in 0..ops {
            match self.next_usize(5) {
                0 if !buf.is_empty() => {
                    let idx = self.next_usize(buf.len());
                    buf[idx] ^= 1u8 << (self.next_usize(8));
                }
                1 if !buf.is_empty() => {
                    let idx = self.next_usize(buf.len());
                    buf[idx] = (self.next_u64() & 0xFF) as u8;
                }
                2 if buf.len() > 2 => {
                    let new_len = 1 + self.next_usize(buf.len() - 1);
                    buf.truncate(new_len);
                }
                3 if buf.len() < 4096 => {
                    let idx = self.next_usize(buf.len() + 1);
                    let byte = (self.next_u64() & 0xFF) as u8;
                    buf.insert(idx, byte);
                }
                _ if buf.len() > 1 => {
                    let idx = self.next_usize(buf.len());
                    buf.remove(idx);
                }
                _ => {}
            }
        }
        buf
    }
}

fn fuzz_iters(default_iters: usize) -> usize {
    std::env::var("OXCEL_FUZZ_ITERS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(default_iters)
}

fn build_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for &(name, body) in entries {
        if writer.start_file(name, opts).is_ok() {
            let _ = writer.write_all(body);
        }
    }
    match writer.finish() {
        Ok(cursor) => cursor.into_inner(),
        Err(_) => Vec::new(),
    }
}

fn build_minimal_template_zip(sheet_xml: &str, workbook_xml: &str) -> Vec<u8> {
    let rels = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#;
    let ct = r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#;
    build_zip(&[
        ("[Content_Types].xml", ct.as_bytes()),
        ("xl/workbook.xml", workbook_xml.as_bytes()),
        ("xl/_rels/workbook.xml.rels", rels.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet_xml.as_bytes()),
    ])
}

#[test]
fn property_base64_roundtrip_and_fuzz_never_panics() {
    let mut rng = Rng::new(0xB45E_6401);
    let iters = fuzz_iters(600);
    for _ in 0..iters {
        let raw = rng.next_bytes(200);
        let enc = crate::crypto::encode_base64(&raw);
        assert_eq!(decode_base64(&enc), Ok(raw));

        let mut noisy = enc.into_bytes();
        let mutated = rng.mutate_bytes(&noisy);
        noisy.clear();
        let as_str = String::from_utf8_lossy(&mutated);
        let _ = decode_base64(&as_str);
    }
}

#[test]
fn fuzz_crypto_agile_xml_and_cfb_never_panics() {
    let mut rng = Rng::new(0xC817_0002);
    let iters = fuzz_iters(200);
    let cfb_iters = (iters / 10).max(20);
    let seed_xml = r#"<encryption xmlns="http://schemas.microsoft.com/office/2006/encryption" xmlns:p="http://schemas.microsoft.com/office/2006/keyEncryptor/password"><keyData saltSize="16" blockSize="16" keyBits="128" hashSize="32" cipherAlgorithm="AES" cipherChaining="ChainingModeCBC" hashAlgorithm="SHA256" saltValue="AAAAAAAAAAAAAAAAAAAAAA=="/><dataIntegrity encryptedHmacKey="AAAAAAAAAAAAAAAAAAAAAA==" encryptedHmacValue="AAAAAAAAAAAAAAAAAAAAAA=="/><keyEncryptors><keyEncryptor uri="http://schemas.microsoft.com/office/2006/keyEncryptor/password"><p:encryptedKey spinCount="10" saltSize="16" blockSize="16" keyBits="128" hashSize="32" cipherAlgorithm="AES" cipherChaining="ChainingModeCBC" hashAlgorithm="SHA256" saltValue="AAAAAAAAAAAAAAAAAAAAAA==" encryptedVerifierHashInput="AAAAAAAAAAAAAAAAAAAAAA==" encryptedVerifierHashValue="AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=" encryptedKeyValue="AAAAAAAAAAAAAAAAAAAAAA=="/></keyEncryptor></keyEncryptors></encryption>"#;

    let fixture_enc = include_bytes!("../../../test/fixtures/encrypted_agile.xlsx");

    for i in 0..iters {
        let xml_bytes = rng.mutate_bytes(seed_xml.as_bytes());
        let xml_str = String::from_utf8_lossy(&xml_bytes);
        let _ = parse_agile_xml(&xml_str);

        if i < cfb_iters {
            let random_blob = if i % 2 == 0 {
                rng.mutate_bytes(fixture_enc)
            } else {
                let mut b = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
                b.extend_from_slice(&rng.next_bytes(512));
                b
            };
            let _ = maybe_decrypt(&random_blob, Some("pw"));
            let _ = maybe_decrypt(&random_blob, None);
        }
    }
}

#[test]
fn fuzz_reader_open_bytes_on_mutated_fixtures_and_random_never_panics() {
    let mut rng = Rng::new(0x8EAD_0003);
    let iters = fuzz_iters(300);
    let fixtures: [&[u8]; 6] = [
        include_bytes!("../../../test/fixtures/broken_dimension_and_errors.xlsx"),
        include_bytes!("../../../test/fixtures/date_1904.xlsx"),
        include_bytes!("../../../test/fixtures/sample.ods"),
        include_bytes!("../../../test/fixtures/sample.xls"),
        include_bytes!("../../../test/fixtures/sample.xlsb"),
        include_bytes!("../../../test/fixtures/sample.xlsm"),
    ];
    let formats: [Option<&str>; 6] = [
        None,
        Some("xlsx"),
        Some("xls"),
        Some("xlsb"),
        Some("ods"),
        Some("xlsm"),
    ];

    for i in 0..iters {
        let data = if i % 4 == 0 {
            rng.next_bytes(512)
        } else {
            let seed = fixtures[i % fixtures.len()];
            rng.mutate_bytes(seed)
        };
        let fmt = formats[i % formats.len()];
        let _ = open_bytes_pure(data, fmt, None);
    }
}

#[test]
fn fuzz_template_render_pure_never_panics_and_produces_valid_zip() {
    let mut rng = Rng::new(0x7E49_0004);
    let iters = fuzz_iters(300);

    let seed_wb = r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="S1" sheetId="1" r:id="rId1"/></sheets><definedNames><definedName name="_xlnm.Print_Titles" localSheetId="0">S1!$1:$1,S1!$A:$B</definedName></definedNames><calcPr calcId="1"/></workbook>"#;
    let seed_sheet = r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><dimension ref="A1:D5"/><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>{{title}}</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>{{items.name}}</t></is></c><c r="B2" t="inlineStr"><is><t>{{items.val}}</t></is></c><c r="C2"><f t="shared" ref="C2:C3" si="0">B2*2</f></c></row><row r="3"><c r="A3" t="inlineStr"><is><t>Sub</t></is></c><c r="B3"><f>SUM(B2:B2)</f></c><c r="C3"><f t="shared" si="0"/></c></row></sheetData><mergeCells count="1"><mergeCell ref="A1:D1"/></mergeCells><autoFilter ref="A1:C3"/><conditionalFormatting sqref="B2:B3 C:C"><cfRule type="expression" priority="1"><formula>B2&gt;0</formula></cfRule></conditionalFormatting><dataValidations count="1"><dataValidation type="list" sqref="B2:B3"><formula1>"A,B"</formula1></dataValidation></dataValidations><hyperlinks><hyperlink ref="A3" r:id="rId1"/></hyperlinks></worksheet>"#;

    let seed_zip = build_minimal_template_zip(seed_sheet, seed_wb);

    let mut scalars = HashMap::new();
    scalars.insert(
        "title".to_string(),
        TemplateVal::Str("=CMD|\x01<>&\"'".to_string()),
    );
    scalars.insert("num".to_string(), TemplateVal::Num(12.5));

    let mut tables: HashMap<String, Vec<HashMap<String, TemplateVal>>> = HashMap::new();
    let row_counts = [0usize, 1, 2, 5];

    for i in 0..iters {
        let count = row_counts[i % row_counts.len()];
        let mut rows = Vec::with_capacity(count);
        for r in 0..count {
            let mut m = HashMap::new();
            m.insert(
                "name".to_string(),
                TemplateVal::Str(format!("row-{r}-\x00-\u{FFFF}-{{{r}}}")),
            );
            m.insert("val".to_string(), TemplateVal::Int(r as i64 * 10));
            rows.push(m);
        }
        tables.insert("items".to_string(), rows);

        let zip_in = match i % 3 {
            0 => rng.mutate_bytes(&seed_zip),
            1 => {
                let mut_sheet = rng.mutate_bytes(seed_sheet.as_bytes());
                let mut_wb = rng.mutate_bytes(seed_wb.as_bytes());
                build_minimal_template_zip(
                    &String::from_utf8_lossy(&mut_sheet),
                    &String::from_utf8_lossy(&mut_wb),
                )
            }
            _ => seed_zip.clone(),
        };

        if let Ok(out_zip) = render_template_pure(zip_in, &scalars, &tables, i % 2 == 0) {
            let opened = ZipArchive::new(Cursor::new(out_zip));
            assert!(opened.is_ok(), "render_template_pure returned invalid ZIP");
            if let Ok(mut arc) = opened {
                for j in 0..arc.len() {
                    if let Ok(mut entry) = arc.by_index(j) {
                        let mut content = Vec::new();
                        let _ = entry.read_to_end(&mut content);
                    }
                }
            }
        }
    }
}

#[test]
fn property_template_ooxml_invariants_across_row_counts() {
    let wb_xml = r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Score &gt; 90" sheetId="1" r:id="rId1"/></sheets><definedNames><definedName name="_xlnm.Print_Titles" localSheetId="0">'Score &gt; 90'!$1:$1,'Score &gt; 90'!$A:$B</definedName><definedName name="TotalCell">'Score &gt; 90'!$B$3</definedName></definedNames></workbook>"#;
    let sheet_xml = r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><dimension ref="A1:D4"/><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>{{{title}}}</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>{{items.name}}</t></is></c><c r="B2" t="inlineStr"><is><t>{{items.val}}</t></is></c><c r="C2"><f t="shared" ref="C2:C3" si="0">sum(b2:b2)</f></c><c r="D2"><f t="array" ref="D2">B2*2</f></c></row><row r="3"><c r="A3" t="inlineStr"><is><t>Sub</t></is></c><c r="B3"><f>SUM(B2:B2)</f></c><c r="C3"><f t="shared" si="0"></f></c></row></sheetData><autoFilter ref="A1:C3"><sortState ref="A2:C3"><sortCondition ref="B2:B3"/></sortState></autoFilter><conditionalFormatting sqref="B2:B2 C:C"><cfRule type="expression" priority="1"><formula>B2&gt;0</formula></cfRule></conditionalFormatting><dataValidations count="1"><dataValidation type="list" sqref="B2"><formula1>$B$2:$B$2</formula1></dataValidation></dataValidations><hyperlinks><hyperlink ref="A2" r:id="rId1"/></hyperlinks><rowBreaks count="1" manualBreakCount="1"><brk id="3" max="16383" man="1"/></rowBreaks></worksheet>"#;

    let base_zip = build_minimal_template_zip(sheet_xml, wb_xml);
    let mut scalars = HashMap::new();
    scalars.insert("title".to_string(), TemplateVal::Str("Report".to_string()));
    scalars.insert(
        "name".to_string(),
        TemplateVal::Str("TopScalar".to_string()),
    );

    for count in [0usize, 1, 3, 7] {
        let mut rows = Vec::with_capacity(count);
        for r in 0..count {
            let mut m = HashMap::new();
            m.insert("name".to_string(), TemplateVal::Str(format!("Item{r}")));
            m.insert("val".to_string(), TemplateVal::Int((r as i64 + 1) * 10));
            rows.push(m);
        }
        let mut tables = HashMap::new();
        tables.insert("items".to_string(), rows);

        let rendered = render_template_pure(base_zip.clone(), &scalars, &tables, true);
        assert!(rendered.is_ok(), "render failed for count={count}");
        let Ok(out_bytes) = rendered else { continue };
        let Ok(mut arc) = ZipArchive::new(Cursor::new(out_bytes)) else {
            continue;
        };

        let mut out_sheet = String::new();
        if let Ok(mut f) = arc.by_name("xl/worksheets/sheet1.xml") {
            let _ = f.read_to_string(&mut out_sheet);
        }
        let mut out_wb = String::new();
        if let Ok(mut f) = arc.by_name("xl/workbook.xml") {
            let _ = f.read_to_string(&mut out_wb);
        }

        assert!(out_sheet.contains("{Report}"));
        assert!(out_wb.contains("fullCalcOnLoad=\"1\""));
        assert!(out_wb.contains("$A:$B"));
        assert!(!out_sheet.contains("t=\"shared\""));
        assert!(!out_sheet.contains("<dataValidations count=\"0\">"));
        assert!(!out_sheet.contains("<hyperlinks></hyperlinks>"));

        let mut reader = quick_xml::Reader::from_str(&out_sheet);
        let mut buf = Vec::new();
        let mut xml_err: Option<String> = None;
        loop {
            buf.clear();
            match reader.read_event_into(&mut buf) {
                Ok(quick_xml::events::Event::Eof) => break,
                Ok(_) => {}
                Err(e) => {
                    xml_err = Some(e.to_string());
                    break;
                }
            }
        }
        assert!(
            xml_err.is_none(),
            "invalid XML for count={count}: {xml_err:?}"
        );

        if count == 0 {
            assert!(!out_sheet.contains("<dataValidations"));
            assert!(!out_sheet.contains("<hyperlinks"));
            assert!(out_sheet.contains("sqref=\"C:C\""));
        } else if count == 3 {
            assert!(out_sheet.contains("ref=\"D4\""));
            assert!(out_sheet.contains("SUM(B2:B4)"));
            assert!(out_sheet.contains("<formula1>$B$2:$B$4</formula1>"));
            assert!(out_sheet.contains("id=\"5\""));
            assert!(out_wb.contains("$B$5"));
        }
    }
}

#[test]
fn reader_rejects_zip_bomb_before_allocation() {
    let zeros = vec![0u8; 16 * 1024 * 1024];
    let bomb = build_zip(&[
        ("[Content_Types].xml", b"<Types/>"),
        ("xl/sharedStrings.xml", &zeros),
    ]);
    assert!(bomb.len() < 100_000);
    let res = open_bytes_pure(bomb, Some("xlsx"), None);
    assert!(res.is_err());
    if let Err(crate::reader::OpenError::IoOrFormat(msg)) = res {
        assert!(
            msg.contains("compression ratio") || msg.contains("safety"),
            "unexpected error: {msg}"
        );
    }
}

#[test]
fn reader_allows_legitimate_repetitive_sheet_and_explicit_max_uncompressed_override() {
    let mut sheet = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
    );
    for r in 1..=200_000 {
        sheet.push_str(&format!(
            r#"<row r="{r}"><c r="A{r}" t="inlineStr"><is><t>STATUS_OK</t></is></c></row>"#
        ));
    }
    sheet.push_str("</sheetData></worksheet>");
    assert!(sheet.len() > 12 * 1024 * 1024);

    let xlsx = build_zip(&[
        ("[Content_Types].xml", b"<Types/>"),
        ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
    ]);
    let mut cursor = std::io::Cursor::new(&xlsx);
    assert!(
        crate::reader::preflight_zip_check(&mut cursor).is_ok(),
        "legitimate repetitive sheet should pass default preflight"
    );

    let zeros = vec![0u8; 16 * 1024 * 1024];
    let high_ratio = build_zip(&[
        ("[Content_Types].xml", b"<Types/>"),
        ("xl/worksheets/sheet1.xml", &zeros),
    ]);
    let mut cursor_default = std::io::Cursor::new(&high_ratio);
    assert!(
        crate::reader::preflight_zip_check(&mut cursor_default).is_err(),
        "extreme ratio should still be rejected by default"
    );
    let mut cursor_override = std::io::Cursor::new(&high_ratio);
    assert!(
        crate::reader::preflight_zip_check_with_limit(&mut cursor_override, Some(32 * 1024 * 1024))
            .is_ok(),
        "explicit max_uncompressed_size should allow entries within the requested limit"
    );
    let mut cursor_too_small = std::io::Cursor::new(&high_ratio);
    assert!(
        crate::reader::preflight_zip_check_with_limit(&mut cursor_too_small, Some(8 * 1024 * 1024))
            .is_err(),
        "explicit max_uncompressed_size must still enforce the byte limit"
    );
}
