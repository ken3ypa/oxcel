#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    reason = "Shared integration test helpers"
)]

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read, Write};

use oxcel_core::template::formula::{col_letters_to_index, split_cell_ref};
use oxcel_core::template::TemplateVal;
use quick_xml::events::Event;
use quick_xml::Reader as XmlReader;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const XML_DECL: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const NS_MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const NS_REL_DOC: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const NS_REL_PKG: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const NS_CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";

pub struct XlsxBuilder {
    sheets: Vec<(String, String)>,
    defined_names: Vec<String>,
    shared_strings: Option<Vec<String>>,
    extra_parts: Vec<(String, String)>,
    extra_overrides: Vec<(String, String)>,
    extra_defaults: Vec<(String, String)>,
}

impl XlsxBuilder {
    pub fn new() -> Self {
        Self {
            sheets: Vec::new(),
            defined_names: Vec::new(),
            shared_strings: None,
            extra_parts: Vec::new(),
            extra_overrides: Vec::new(),
            extra_defaults: Vec::new(),
        }
    }

    pub fn sheet(mut self, name: impl Into<String>, inner_xml: impl Into<String>) -> Self {
        self.sheets.push((name.into(), inner_xml.into()));
        self
    }

    pub fn print_area(mut self, sheet_idx: usize, formula: impl Into<String>) -> Self {
        self.defined_names.push(format!(
            r#"<definedName name="_xlnm.Print_Area" localSheetId="{sheet_idx}">{}</definedName>"#,
            formula.into()
        ));
        self
    }

    pub fn shared_strings(mut self, strings: &[&str]) -> Self {
        self.shared_strings = Some(strings.iter().map(|s| (*s).to_string()).collect());
        self
    }

    pub fn default_content_type(
        mut self,
        ext: impl Into<String>,
        content_type: impl Into<String>,
    ) -> Self {
        self.extra_defaults.push((ext.into(), content_type.into()));
        self
    }

    pub fn part(
        mut self,
        path: impl Into<String>,
        content_type: Option<&str>,
        body: impl Into<String>,
    ) -> Self {
        let path = path.into();
        if let Some(ct) = content_type {
            self.extra_overrides
                .push((format!("/{path}"), ct.to_string()));
        }
        self.extra_parts.push((path, body.into()));
        self
    }

    pub fn build(self) -> Vec<u8> {
        let mut entries: Vec<(String, String)> = Vec::new();
        let mut ct_defaults = vec![
            (
                "rels".to_string(),
                "application/vnd.openxmlformats-package.relationships+xml".to_string(),
            ),
            ("xml".to_string(), "application/xml".to_string()),
        ];
        ct_defaults.extend(self.extra_defaults);

        let mut ct_overrides = vec![(
            "/xl/workbook.xml".to_string(),
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"
                .to_string(),
        )];
        let mut wb_sheets_xml = String::new();
        let mut wb_rels_xml = String::new();

        for (i, (name, inner)) in self.sheets.iter().enumerate() {
            let idx = i + 1;
            let rel_id = format!("rId{idx}");
            let path = format!("xl/worksheets/sheet{idx}.xml");

            ct_overrides.push((
                format!("/{path}"),
                "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"
                    .to_string(),
            ));
            wb_sheets_xml.push_str(&format!(
                r#"<sheet name="{name}" sheetId="{idx}" r:id="{rel_id}"/>"#
            ));
            wb_rels_xml.push_str(&format!(
                r#"<Relationship Id="{rel_id}" Type="{NS_REL_DOC}/worksheet" Target="worksheets/sheet{idx}.xml"/>"#
            ));

            let ws_xml = format!(
                r#"{XML_DECL}<worksheet xmlns="{NS_MAIN}" xmlns:r="{NS_REL_DOC}">{inner}</worksheet>"#
            );
            entries.push((path, ws_xml));
        }

        if let Some(strings) = self.shared_strings {
            let rid = format!("rId{}", self.sheets.len() + 1);
            ct_overrides.push((
                "/xl/sharedStrings.xml".to_string(),
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"
                    .to_string(),
            ));
            wb_rels_xml.push_str(&format!(
                r#"<Relationship Id="{rid}" Type="{NS_REL_DOC}/sharedStrings" Target="sharedStrings.xml"/>"#
            ));
            let items: String = strings
                .iter()
                .map(|s| format!("<si><t>{s}</t></si>"))
                .collect();
            let sst = format!(
                r#"{XML_DECL}<sst xmlns="{NS_MAIN}" count="{n}" uniqueCount="{n}">{items}</sst>"#,
                n = strings.len()
            );
            entries.push(("xl/sharedStrings.xml".to_string(), sst));
        }

        ct_overrides.extend(self.extra_overrides);
        entries.extend(self.extra_parts);

        let defined_names_xml = if self.defined_names.is_empty() {
            String::new()
        } else {
            format!(
                "<definedNames>{}</definedNames>",
                self.defined_names.join("")
            )
        };
        let workbook_xml = format!(
            r#"{XML_DECL}<workbook xmlns="{NS_MAIN}" xmlns:r="{NS_REL_DOC}"><sheets>{wb_sheets_xml}</sheets>{defined_names_xml}</workbook>"#
        );
        let wb_rels = format!(
            r#"{XML_DECL}<Relationships xmlns="{NS_REL_PKG}">{wb_rels_xml}</Relationships>"#
        );
        let root_rels = format!(
            r#"{XML_DECL}<Relationships xmlns="{NS_REL_PKG}"><Relationship Id="rId1" Type="{NS_REL_DOC}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
        );
        let defaults_xml: String = ct_defaults
            .iter()
            .map(|(ext, ct)| format!(r#"<Default Extension="{ext}" ContentType="{ct}"/>"#))
            .collect();
        let overrides_xml: String = ct_overrides
            .iter()
            .map(|(part, ct)| format!(r#"<Override PartName="{part}" ContentType="{ct}"/>"#))
            .collect();
        let content_types =
            format!(r#"{XML_DECL}<Types xmlns="{NS_CT}">{defaults_xml}{overrides_xml}</Types>"#);

        let mut cur = Cursor::new(Vec::new());
        {
            let mut zw = ZipWriter::new(&mut cur);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            for (name, body) in [
                ("[Content_Types].xml", content_types.as_str()),
                ("_rels/.rels", root_rels.as_str()),
                ("xl/workbook.xml", workbook_xml.as_str()),
                ("xl/_rels/workbook.xml.rels", wb_rels.as_str()),
            ] {
                zw.start_file(name, opts).unwrap();
                zw.write_all(body.as_bytes()).unwrap();
            }
            for (name, body) in &entries {
                zw.start_file(name, opts).unwrap();
                zw.write_all(body.as_bytes()).unwrap();
            }
            zw.finish().unwrap();
        }
        cur.into_inner()
    }
}

pub fn make_items_table(count: usize) -> HashMap<String, Vec<HashMap<String, TemplateVal>>> {
    let rows = (0..count)
        .map(|i| {
            HashMap::from([
                ("name".to_string(), TemplateVal::Str(format!("Item_{i}"))),
                ("val".to_string(), TemplateVal::Int((i as i64 + 1) * 10)),
            ])
        })
        .collect();
    HashMap::from([("items".to_string(), rows)])
}

pub fn read_and_validate_ooxml_zip(xlsx_bytes: &[u8]) -> HashMap<String, String> {
    let mut archive = ZipArchive::new(Cursor::new(xlsx_bytes)).expect("valid zip");
    let mut seen_lower = HashSet::new();
    let mut parts = HashMap::new();

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        assert!(
            seen_lower.insert(name.to_ascii_lowercase()),
            "duplicate zip entry {name}"
        );
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf).unwrap();

        if name.ends_with(".xml") || name.ends_with(".rels") {
            let text = String::from_utf8(buf).expect("utf-8 xml");
            assert_xml_well_formed(&name, &text);
            parts.insert(name, text);
        } else if name.ends_with(".vml") {
            parts.insert(name, String::from_utf8(buf).expect("utf-8 vml"));
        }
    }

    assert!(seen_lower.contains("[content_types].xml"));
    assert!(seen_lower.contains("_rels/.rels"));
    assert!(seen_lower.contains("xl/workbook.xml"));

    for (name, xml) in &parts {
        if name.starts_with("xl/worksheets/") && name.ends_with(".xml") && !name.contains("/_rels/")
        {
            assert_worksheet_invariants(name, xml);
        }
    }

    parts
}

fn assert_xml_well_formed(name: &str, xml: &str) {
    let mut reader = XmlReader::from_str(xml);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => panic!("malformed XML in {name}: {e}"),
        }
        buf.clear();
    }
}

fn assert_worksheet_invariants(name: &str, sheet_xml: &str) {
    let mut reader = XmlReader::from_str(sheet_xml);
    let mut buf = Vec::new();
    let mut prev_row: u32 = 0;
    let mut cur_row: Option<u32> = None;
    let mut prev_col: Option<usize> = None;
    let mut bounds = (u32::MAX, 0u32, usize::MAX, 0usize);
    let mut dim_ref: Option<String> = None;
    let mut merge_refs: Vec<String> = Vec::new();
    let mut merge_count_attr: Option<usize> = None;

    loop {
        match reader.read_event_into(&mut buf).unwrap() {
            Event::Start(e) | Event::Empty(e) => match e.local_name().as_ref() {
                "dimension" => {
                    dim_ref = attr_value(&e, "ref");
                }
                "row" => {
                    if let Some(r_str) = attr_value(&e, "r") {
                        let r: u32 = r_str.parse().unwrap();
                        assert!(
                            r > prev_row,
                            "{name}: rows not strictly ascending ({r} <= {prev_row})"
                        );
                        prev_row = r;
                        cur_row = Some(r);
                        prev_col = None;
                    }
                }
                "c" => {
                    if let Some(cref) = attr_value(&e, "r") {
                        let (col_str, r) = split_cell_ref(&cref).expect("valid cell ref");
                        let c = col_letters_to_index(col_str);
                        if let Some(parent_r) = cur_row {
                            assert_eq!(r, parent_r, "{name}: cell {cref} != parent row {parent_r}");
                        }
                        if let Some(pc) = prev_col {
                            assert!(c > pc, "{name}: cells not ascending in row {r} ({cref})");
                        }
                        prev_col = Some(c);
                        bounds = (
                            bounds.0.min(r),
                            bounds.1.max(r),
                            bounds.2.min(c),
                            bounds.3.max(c),
                        );
                    }
                }
                "mergeCells" => {
                    merge_count_attr = attr_value(&e, "count").map(|v| v.parse().unwrap());
                }
                "mergeCell" => {
                    if let Some(mref) = attr_value(&e, "ref") {
                        merge_refs.push(mref);
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    if let Some(count) = merge_count_attr {
        assert_eq!(count, merge_refs.len(), "{name}: mergeCells count mismatch");
    }

    let (min_r, max_r, min_c, max_c) = bounds;
    if let (Some(dref), true) = (dim_ref, max_r > 0) {
        let (s, e) = dref.split_once(':').unwrap_or((&dref, &dref));
        let (sc, sr) = split_cell_ref(s).expect("valid dim start");
        let (ec, er) = split_cell_ref(e).expect("valid dim end");
        assert!(
            sr <= min_r
                && er >= max_r
                && col_letters_to_index(sc) <= min_c
                && col_letters_to_index(ec) >= max_c,
            "{name}: dimension {dref} does not cover ({min_r}..={max_r}, {min_c}..={max_c})"
        );
    }
}

fn attr_value(e: &quick_xml::events::BytesStart<'_>, key: &str) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|a| a.key.as_ref() == key)
        .map(|a| a.value.as_ref().to_string())
}
