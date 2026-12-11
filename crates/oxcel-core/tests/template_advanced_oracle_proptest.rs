#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    reason = "Integration test helpers and proptest harness"
)]

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read, Write};

use calamine::Data;
use oxcel_core::reader::open_bytes_pure;
use oxcel_core::template::{render_template_pure, TemplateVal};
use proptest::prelude::*;
use quick_xml::events::Event;
use quick_xml::Reader as XmlReader;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

fn write_zip(entries: &[(&str, &str)]) -> Vec<u8> {
    let mut cur = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut cur);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for &(name, body) in entries {
            zw.start_file(name, opts).unwrap();
            zw.write_all(body.as_bytes()).unwrap();
        }
        zw.finish().unwrap();
    }
    cur.into_inner()
}

fn read_all_xml_entries(xlsx_bytes: &[u8]) -> HashMap<String, String> {
    let mut archive = ZipArchive::new(Cursor::new(xlsx_bytes)).expect("valid zip");
    let mut seen = HashSet::new();
    let mut out = HashMap::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        assert!(
            seen.insert(name.to_ascii_lowercase()),
            "duplicate zip entry {name}"
        );
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf).unwrap();
        if name.ends_with(".xml") || name.ends_with(".rels") {
            let text = String::from_utf8(buf).expect("utf-8 xml");
            let mut reader = XmlReader::from_str(&text);
            let mut ev_buf = Vec::new();
            loop {
                match reader.read_event_into(&mut ev_buf) {
                    Ok(Event::Eof) => break,
                    Ok(_) => {}
                    Err(e) => panic!("malformed XML in {name}: {e}"),
                }
                ev_buf.clear();
            }
            out.insert(name, text);
        } else if name.ends_with(".vml") {
            out.insert(name, String::from_utf8(buf).expect("utf-8 vml"));
        }
    }
    out
}

fn make_items_table(count: usize) -> HashMap<String, Vec<HashMap<String, TemplateVal>>> {
    let mut rows = Vec::with_capacity(count);
    for i in 0..count {
        let mut row = HashMap::new();
        row.insert("name".to_string(), TemplateVal::Str(format!("Item_{i}")));
        row.insert("val".to_string(), TemplateVal::Int((i as i64 + 1) * 10));
        rows.push(row);
    }
    let mut tables = HashMap::new();
    tables.insert("items".to_string(), rows);
    tables
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn multisheet_quoted_name_and_external_ref_matches_oracle(item_count in 0usize..=5) {
        let ct = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
            <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
            <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
            <Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\
            <Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>\
            <Override PartName=\"/xl/worksheets/sheet2.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>\
            </Types>";
        let root_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
            <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/>\
            </Relationships>";
        let wb_xml = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
            <sheets>\
              <sheet name=\"Summary\" sheetId=\"1\" r:id=\"rId1\"/>\
              <sheet name=\"Sales, 2026\" sheetId=\"2\" r:id=\"rId2\"/>\
            </sheets>\
            </workbook>";
        let wb_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
            <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/>\
            <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet2.xml\"/>\
            </Relationships>";
        let summary_xml = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
            <dimension ref=\"A1:D1\"/>\
            <sheetData>\
              <row r=\"1\">\
                <c r=\"A1\"><f>SUM('Sales, 2026'!B2:B2)</f><v>0</v></c>\
                <c r=\"B1\"><f>'Sales, 2026'!B2*2</f><v>0</v></c>\
                <c r=\"C1\"><f>'Sales, 2026'!B3</f><v>0</v></c>\
                <c r=\"D1\"><f>[1]'Sales, 2026'!B2</f><v>0</v></c>\
              </row>\
            </sheetData>\
            </worksheet>";
        let sales_xml = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
            <dimension ref=\"A1:B3\"/>\
            <sheetData>\
              <row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>Item</t></is></c><c r=\"B1\" t=\"inlineStr\"><is><t>Val</t></is></c></row>\
              <row r=\"2\"><c r=\"A2\" t=\"inlineStr\"><is><t>{{items.name}}</t></is></c><c r=\"B2\" t=\"inlineStr\"><is><t>{{items.val}}</t></is></c></row>\
              <row r=\"3\"><c r=\"A3\" t=\"inlineStr\"><is><t>Footer</t></is></c><c r=\"B3\"><v>999</v></c></row>\
            </sheetData>\
            </worksheet>";

        let tpl = write_zip(&[
            ("[Content_Types].xml", ct),
            ("_rels/.rels", root_rels),
            ("xl/workbook.xml", wb_xml),
            ("xl/_rels/workbook.xml.rels", wb_rels),
            ("xl/worksheets/sheet1.xml", summary_xml),
            ("xl/worksheets/sheet2.xml", sales_xml),
        ]);

        let rendered = render_template_pure(tpl, &HashMap::new(), &make_items_table(item_count), false)
            .expect("multisheet render should succeed");
        let _xmls = read_all_xml_entries(&rendered);

        let mut wb = open_bytes_pure(rendered, Some("xlsx"), None).unwrap();
        let formulas = wb.worksheet_formula("Summary").unwrap();

        let expected_sum = if item_count == 0 {
            "SUM('Sales, 2026'!#REF!)".to_string()
        } else {
            format!("SUM('Sales, 2026'!B2:B{})", 1 + item_count)
        };
        let expected_single = if item_count == 0 {
            "'Sales, 2026'!#REF!*2".to_string()
        } else {
            "'Sales, 2026'!B2*2".to_string()
        };
        let expected_footer = format!("'Sales, 2026'!B{}", 2 + item_count);

        prop_assert_eq!(formulas.get_value((0, 0)).map(String::as_str), Some(expected_sum.as_str()));
        prop_assert_eq!(formulas.get_value((0, 1)).map(String::as_str), Some(expected_single.as_str()));
        prop_assert_eq!(formulas.get_value((0, 2)).map(String::as_str), Some(expected_footer.as_str()));
        prop_assert_eq!(formulas.get_value((0, 3)).map(String::as_str), Some("[1]'Sales, 2026'!B2"));
    }

    #[test]
    fn vertical_merge_spanning_table_shrink_and_degenerate_drop_matches_oracle(item_count in 0usize..=5) {
        let ct = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
            <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
            <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
            <Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\
            <Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>\
            </Types>";
        let root_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
            <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/>\
            </Relationships>";
        let wb_xml = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
            <sheets><sheet name=\"M\" sheetId=\"1\" r:id=\"rId1\"/></sheets>\
            </workbook>";
        let wb_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
            <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/>\
            </Relationships>";
        let sheet_xml = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
            <dimension ref=\"A1:D3\"/>\
            <sheetData>\
              <row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>Sidebar</t></is></c><c r=\"B1\" t=\"inlineStr\"><is><t>Hdr</t></is></c></row>\
              <row r=\"2\"><c r=\"B2\" t=\"inlineStr\"><is><t>{{items.name}}</t></is></c><c r=\"D2\" t=\"inlineStr\"><is><t>RightMerge</t></is></c></row>\
              <row r=\"3\"><c r=\"B3\" t=\"inlineStr\"><is><t>Footer</t></is></c></row>\
            </sheetData>\
            <mergeCells count=\"2\">\
              <mergeCell ref=\"A1:A3\"/>\
              <mergeCell ref=\"D2:D3\"/>\
            </mergeCells>\
            </worksheet>";

        let tpl = write_zip(&[
            ("[Content_Types].xml", ct),
            ("_rels/.rels", root_rels),
            ("xl/workbook.xml", wb_xml),
            ("xl/_rels/workbook.xml.rels", wb_rels),
            ("xl/worksheets/sheet1.xml", sheet_xml),
        ]);

        let rendered = render_template_pure(tpl, &HashMap::new(), &make_items_table(item_count), false)
            .expect("vertical merge render should succeed");
        let _xmls = read_all_xml_entries(&rendered);

        let mut wb = open_bytes_pure(rendered, Some("xlsx"), None).unwrap();
        let mut merges: Vec<(u32, u32, u32, u32)> = wb
            .merged_regions_raw("M")
            .unwrap()
            .into_iter()
            .map(|d| (d.start.0, d.start.1, d.end.0, d.end.1))
            .collect();
        merges.sort_unstable();

        let last_row_0 = (1 + item_count) as u32;
        let expected = if item_count == 0 {
            vec![(0, 0, last_row_0, 0)]
        } else {
            vec![(0, 0, last_row_0, 0), (1, 3, last_row_0, 3)]
        };
        prop_assert_eq!(merges, expected);
    }

    #[test]
    fn full_ooxml_parts_and_shared_formula_match_oracle(item_count in 0usize..=4) {
        let ct = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
            <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
            <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
            <Default Extension=\"vml\" ContentType=\"application/vnd.openxmlformats-officedocument.vmlDrawing\"/>\
            <Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\
            <Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>\
            <Override PartName=\"/xl/tables/table1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml\"/>\
            <Override PartName=\"/xl/comments1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.comments+xml\"/>\
            <Override PartName=\"/xl/drawings/drawing1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.drawing+xml\"/>\
            <Override PartName=\"/xl/charts/chart1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.drawingml.chart+xml\"/>\
            </Types>";
        let root_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
            <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/>\
            </Relationships>";
        let wb_xml = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
            <sheets><sheet name=\"Data\" sheetId=\"1\" r:id=\"rId1\"/></sheets>\
            </workbook>";
        let wb_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
            <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/>\
            </Relationships>";
        let sheet_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
            <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/table\" Target=\"../tables/table1.xml\"/>\
            <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments\" Target=\"../comments1.xml\"/>\
            <Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/vmlDrawing\" Target=\"../drawings/vmlDrawing1.vml\"/>\
            <Relationship Id=\"rId4\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing\" Target=\"../drawings/drawing1.xml\"/>\
            </Relationships>";
        let sheet_xml = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
            <dimension ref=\"A1:C3\"/>\
            <sheetData>\
              <row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>Name</t></is></c><c r=\"B1\" t=\"inlineStr\"><is><t>Val</t></is></c><c r=\"C1\" t=\"inlineStr\"><is><t>Calc</t></is></c></row>\
              <row r=\"2\"><c r=\"A2\" t=\"inlineStr\"><is><t>{{items.name}}</t></is></c><c r=\"B2\" t=\"inlineStr\"><is><t>{{items.val}}</t></is></c><c r=\"C2\"><f t=\"shared\" ref=\"C2:C2\" si=\"0\">B2*10</f><v>0</v></c></row>\
              <row r=\"3\"><c r=\"A3\" t=\"inlineStr\"><is><t>Footer</t></is></c><c r=\"B3\"><v>1</v></c><c r=\"C3\"><f t=\"shared\" si=\"0\"/></c></row>\
            </sheetData>\
            <autoFilter ref=\"A1:C2\"/>\
            <conditionalFormatting sqref=\"B2:B2\"><cfRule type=\"cellIs\" operator=\"greaterThan\" priority=\"1\"><formula>0</formula></cfRule></conditionalFormatting>\
            <dataValidations count=\"1\"><dataValidation type=\"whole\" sqref=\"B2:B5\"><formula1>0</formula1></dataValidation></dataValidations>\
            <drawing r:id=\"rId4\"/>\
            <legacyDrawing r:id=\"rId3\"/>\
            <tableParts count=\"1\"><tablePart r:id=\"rId1\"/></tableParts>\
            </worksheet>";
        let table_xml = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <table xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" id=\"1\" name=\"T1\" displayName=\"T1\" ref=\"A1:C2\" headerRowCount=\"1\">\
            <autoFilter ref=\"A1:C2\"/>\
            <tableColumns count=\"3\"><tableColumn id=\"1\" name=\"Name\"/><tableColumn id=\"2\" name=\"Val\"/><tableColumn id=\"3\" name=\"Calc\"/></tableColumns>\
            </table>";
        let comments_xml = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <comments xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
            <commentList><comment ref=\"A3\" authorId=\"0\"><text><t>FootNote</t></text></comment></commentList>\
            </comments>";
        let vml_xml = "<xml xmlns:x=\"urn:schemas-microsoft-com:office:excel\"><v:shape><x:ClientData><x:Anchor>0, 0, 2, 0, 2, 0, 3, 0</x:Anchor><x:Row>2</x:Row></x:ClientData></v:shape></xml>";
        let drawing_xml = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <xdr:wsDr xmlns:xdr=\"http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing\">\
            <xdr:twoCellAnchor><xdr:from><xdr:col>0</xdr:col><xdr:row>2</xdr:row></xdr:from><xdr:to><xdr:col>3</xdr:col><xdr:row>4</xdr:row></xdr:to></xdr:twoCellAnchor>\
            </xdr:wsDr>";
        let drawing_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
            <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart\" Target=\"../charts/chart1.xml\"/>\
            </Relationships>";
        let chart_xml = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <c:chartSpace xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\">\
            <c:f>Data!$B$2:$B$2</c:f>\
            </c:chartSpace>";

        let tpl = write_zip(&[
            ("[Content_Types].xml", ct),
            ("_rels/.rels", root_rels),
            ("xl/workbook.xml", wb_xml),
            ("xl/_rels/workbook.xml.rels", wb_rels),
            ("xl/worksheets/sheet1.xml", sheet_xml),
            ("xl/worksheets/_rels/sheet1.xml.rels", sheet_rels),
            ("xl/tables/table1.xml", table_xml),
            ("xl/comments1.xml", comments_xml),
            ("xl/drawings/vmlDrawing1.vml", vml_xml),
            ("xl/drawings/drawing1.xml", drawing_xml),
            ("xl/drawings/_rels/drawing1.xml.rels", drawing_rels),
            ("xl/charts/chart1.xml", chart_xml),
        ]);

        let rendered = render_template_pure(tpl, &HashMap::new(), &make_items_table(item_count), false)
            .expect("full OOXML parts render should succeed");
        let xmls = read_all_xml_entries(&rendered);

        let out_sheet = &xmls["xl/worksheets/sheet1.xml"];
        let out_comments = &xmls["xl/comments1.xml"];
        let out_vml = &xmls["xl/drawings/vmlDrawing1.vml"];
        let out_drawing = &xmls["xl/drawings/drawing1.xml"];
        let out_chart = &xmls["xl/charts/chart1.xml"];

        let footer_row_1 = 2 + item_count;
        let footer_row_0 = 1 + item_count;
        prop_assert!(out_comments.contains(&format!("ref=\"A{footer_row_1}\"")), "comments={out_comments}");
        prop_assert!(out_vml.contains(&format!("<x:Row>{footer_row_0}</x:Row>")), "vml={out_vml}");
        prop_assert!(out_drawing.contains(&format!("<xdr:row>{footer_row_0}</xdr:row>")), "drawing={out_drawing}");

        if item_count == 0 {
            prop_assert!(!out_sheet.contains("<tablePart"), "empty tablePart must be stripped: {out_sheet}");
            prop_assert!(out_chart.contains("#REF!"), "chart ref for deleted range: {out_chart}");
        } else {
            let last_data = 1 + item_count;
            let out_table = &xmls["xl/tables/table1.xml"];
            prop_assert!(out_table.contains(&format!("ref=\"A1:C{last_data}\"")), "table={out_table}");
            prop_assert!(out_sheet.contains(&format!("autoFilter ref=\"A1:C{last_data}\"")), "sheet={out_sheet}");
            prop_assert!(out_sheet.contains(&format!("sqref=\"B2:B{last_data}\"")), "cf={out_sheet}");
            prop_assert!(out_chart.contains(&format!("<c:f>Data!$B$2:$B${last_data}</c:f>")), "chart={out_chart}");

            let mut wb = open_bytes_pure(rendered, Some("xlsx"), None).unwrap();
            let formulas = wb.worksheet_formula("Data").unwrap();
            for i in 0..item_count {
                let r0 = (1 + i) as u32;
                let r1 = 2 + i;
                let expected_f = format!("B{r1}*10");
                prop_assert_eq!(formulas.get_value((r0, 2)).map(String::as_str), Some(expected_f.as_str()));
            }
            let expected_footer_f = format!("B{footer_row_1}*10");
            prop_assert_eq!(
                formulas.get_value((footer_row_0 as u32, 2)).map(String::as_str),
                Some(expected_footer_f.as_str())
            );
        }
    }

    #[test]
    fn shared_strings_and_inline_str_templates_render_identically(
        item_count in 0usize..=5,
        title in "[A-Za-z0-9 日本語&<>]{1,12}",
    ) {
        let root_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
            <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/>\
            </Relationships>";
        let wb_xml = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
            <sheets><sheet name=\"S\" sheetId=\"1\" r:id=\"rId1\"/></sheets>\
            </workbook>";

        let ct_inline = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
            <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
            <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
            <Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\
            <Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>\
            </Types>";
        let wb_rels_inline = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
            <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/>\
            </Relationships>";
        let sheet_inline = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
            <dimension ref=\"A1:B3\"/>\
            <sheetData>\
              <row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>Title: {{title}}</t></is></c></row>\
              <row r=\"2\"><c r=\"A2\" t=\"inlineStr\"><is><t>{{items.name}}</t></is></c><c r=\"B2\" t=\"inlineStr\"><is><t>{{items.val}}</t></is></c></row>\
              <row r=\"3\"><c r=\"A3\" t=\"inlineStr\"><is><t>Total</t></is></c><c r=\"B3\"><f>SUM(B2:B2)</f><v>0</v></c></row>\
            </sheetData>\
            </worksheet>";

        let ct_shared = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
            <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
            <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
            <Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\
            <Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>\
            <Override PartName=\"/xl/sharedStrings.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml\"/>\
            </Types>";
        let wb_rels_shared = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
            <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/>\
            <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings\" Target=\"sharedStrings.xml\"/>\
            </Relationships>";
        let shared_strings = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <sst xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" count=\"4\" uniqueCount=\"4\">\
            <si><t>Title: {{title}}</t></si>\
            <si><t>{{items.name}}</t></si>\
            <si><t>{{items.val}}</t></si>\
            <si><t>Total</t></si>\
            </sst>";
        let sheet_shared = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
            <worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
            <dimension ref=\"A1:B3\"/>\
            <sheetData>\
              <row r=\"1\"><c r=\"A1\" t=\"s\"><v>0</v></c></row>\
              <row r=\"2\"><c r=\"A2\" t=\"s\"><v>1</v></c><c r=\"B2\" t=\"s\"><v>2</v></c></row>\
              <row r=\"3\"><c r=\"A3\" t=\"s\"><v>3</v></c><c r=\"B3\"><f>SUM(B2:B2)</f><v>0</v></c></row>\
            </sheetData>\
            </worksheet>";

        let tpl_inline = write_zip(&[
            ("[Content_Types].xml", ct_inline),
            ("_rels/.rels", root_rels),
            ("xl/workbook.xml", wb_xml),
            ("xl/_rels/workbook.xml.rels", wb_rels_inline),
            ("xl/worksheets/sheet1.xml", sheet_inline),
        ]);
        let tpl_shared = write_zip(&[
            ("[Content_Types].xml", ct_shared),
            ("_rels/.rels", root_rels),
            ("xl/workbook.xml", wb_xml),
            ("xl/_rels/workbook.xml.rels", wb_rels_shared),
            ("xl/sharedStrings.xml", shared_strings),
            ("xl/worksheets/sheet1.xml", sheet_shared),
        ]);

        let mut scalars = HashMap::new();
        scalars.insert("title".to_string(), TemplateVal::Str(title));
        let tables = make_items_table(item_count);

        let out_inline = render_template_pure(tpl_inline, &scalars, &tables, false).unwrap();
        let out_shared = render_template_pure(tpl_shared, &scalars, &tables, false).unwrap();

        let _ = read_all_xml_entries(&out_inline);
        let _ = read_all_xml_entries(&out_shared);

        let mut wb_inline = open_bytes_pure(out_inline, Some("xlsx"), None).unwrap();
        let mut wb_shared = open_bytes_pure(out_shared, Some("xlsx"), None).unwrap();

        let r_inline = wb_inline.worksheet_range("S").unwrap();
        let r_shared = wb_shared.worksheet_range("S").unwrap();
        let f_inline = wb_inline.worksheet_formula("S").unwrap();
        let f_shared = wb_shared.worksheet_formula("S").unwrap();

        let rows_inline: Vec<Vec<Data>> = r_inline.rows().map(<[Data]>::to_vec).collect();
        let rows_shared: Vec<Vec<Data>> = r_shared.rows().map(<[Data]>::to_vec).collect();
        let forms_inline: Vec<Vec<String>> = f_inline.rows().map(<[String]>::to_vec).collect();
        let forms_shared: Vec<Vec<String>> = f_shared.rows().map(<[String]>::to_vec).collect();

        prop_assert_eq!(rows_inline, rows_shared);
        prop_assert_eq!(forms_inline, forms_shared);
    }
}
