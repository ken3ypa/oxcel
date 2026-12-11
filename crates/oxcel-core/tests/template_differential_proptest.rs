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
use oxcel_core::template::formula::{
    col_index_to_letters, col_letters_to_index, rewrite_formula_refs, shift_a1_range,
    shift_row_num_checked, split_cell_ref, RowTransformMap,
};
use oxcel_core::template::{render_template_pure, TemplateVal};
use proptest::prelude::*;
use quick_xml::events::Event;
use quick_xml::Reader as XmlReader;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

#[derive(Clone, Debug)]
enum SpecRow {
    Header {
        title_placeholder: bool,
    },
    TableRow {
        table_idx: usize,
        with_rel_formula: bool,
        with_abs_formula: bool,
    },
    SummaryRow {
        sum_table_idx: usize,
        ref_single_table_idx: usize,
    },
    Footer,
}

#[derive(Clone, Debug)]
struct TemplateSpec {
    rows: Vec<SpecRow>,
    table_counts: [usize; 3],
    merge_header: bool,
    merge_footer: bool,
    has_print_area: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum OracleCell {
    Str(String),
    Int(i64),
    Formula(String),
}

#[derive(Clone, Debug)]
struct OracleResult {
    rows: Vec<(u32, Vec<(usize, OracleCell)>)>,
    merges: Vec<(u32, usize, u32, usize)>,
    print_area: Option<String>,
}

fn oracle_eval(spec: &TemplateSpec, title: &str, footer: &str) -> OracleResult {
    let mut orig_to_new: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut table_orig_rows: [Option<u32>; 3] = [None, None, None];
    let mut header_orig_row: Option<u32> = None;
    let mut footer_orig_row: Option<u32> = None;

    let mut cur_new_row: u32 = 1;
    for (idx, row) in spec.rows.iter().enumerate() {
        let orig_r = (idx as u32) + 1;
        match *row {
            SpecRow::Header { .. } => {
                header_orig_row = Some(orig_r);
                orig_to_new.insert(orig_r, vec![cur_new_row]);
                cur_new_row += 1;
            }
            SpecRow::TableRow { table_idx, .. } => {
                table_orig_rows[table_idx] = Some(orig_r);
                let count = spec.table_counts[table_idx];
                let mut mapped = Vec::with_capacity(count);
                for _ in 0..count {
                    mapped.push(cur_new_row);
                    cur_new_row += 1;
                }
                orig_to_new.insert(orig_r, mapped);
            }
            SpecRow::SummaryRow { .. } => {
                orig_to_new.insert(orig_r, vec![cur_new_row]);
                cur_new_row += 1;
            }
            SpecRow::Footer => {
                footer_orig_row = Some(orig_r);
                orig_to_new.insert(orig_r, vec![cur_new_row]);
                cur_new_row += 1;
            }
        }
    }

    let mut out_rows: Vec<(u32, Vec<(usize, OracleCell)>)> = Vec::new();
    for (idx, row) in spec.rows.iter().enumerate() {
        let orig_r = (idx as u32) + 1;
        let new_rows = &orig_to_new[&orig_r];
        match *row {
            SpecRow::Header { title_placeholder } => {
                let text = if title_placeholder {
                    title.to_string()
                } else {
                    "StaticHeader".to_string()
                };
                out_rows.push((
                    new_rows[0],
                    vec![(0, OracleCell::Str(text)), (1, OracleCell::Int(100))],
                ));
            }
            SpecRow::TableRow {
                table_idx,
                with_rel_formula,
                with_abs_formula,
            } => {
                for (item_i, &nr) in new_rows.iter().enumerate() {
                    let mut cells = vec![
                        (0, OracleCell::Str(format!("t{table_idx}_r{item_i}"))),
                        (
                            1,
                            OracleCell::Int(((table_idx as i64) + 1) * 10 + (item_i as i64)),
                        ),
                    ];
                    if with_rel_formula {
                        cells.push((2, OracleCell::Formula(format!("B{nr}+1"))));
                    }
                    if with_abs_formula {
                        let abs_ref = match header_orig_row.and_then(|hr| orig_to_new[&hr].first())
                        {
                            Some(&hr_new) => format!("$B${hr_new}"),
                            None => "$B$1".to_string(),
                        };
                        cells.push((3, OracleCell::Formula(format!("B{nr}+{abs_ref}"))));
                    }
                    out_rows.push((nr, cells));
                }
            }
            SpecRow::SummaryRow {
                sum_table_idx,
                ref_single_table_idx,
            } => {
                let sum_ref =
                    match table_orig_rows[sum_table_idx].map(|tr| orig_to_new[&tr].as_slice()) {
                        Some(mapped) if !mapped.is_empty() => {
                            format!("SUM(B{}:B{})", mapped[0], mapped[mapped.len() - 1])
                        }
                        _ => "SUM(#REF!)".to_string(),
                    };
                let single_ref = match table_orig_rows[ref_single_table_idx]
                    .and_then(|tr| orig_to_new[&tr].first().copied())
                {
                    Some(first_r) => format!("B{first_r}*2"),
                    None => "#REF!*2".to_string(),
                };
                out_rows.push((
                    new_rows[0],
                    vec![
                        (0, OracleCell::Str("Summary".to_string())),
                        (1, OracleCell::Formula(sum_ref)),
                        (2, OracleCell::Formula(single_ref)),
                    ],
                ));
            }
            SpecRow::Footer => {
                out_rows.push((new_rows[0], vec![(0, OracleCell::Str(footer.to_string()))]));
            }
        }
    }

    let mut merges = Vec::new();
    if spec.merge_header {
        if let Some(hr) = header_orig_row {
            if let Some(&nr) = orig_to_new[&hr].first() {
                merges.push((nr, 0, nr, 1));
            }
        }
    }
    if spec.merge_footer {
        if let Some(fr) = footer_orig_row {
            if let Some(&nr) = orig_to_new[&fr].first() {
                merges.push((nr, 0, nr, 2));
            }
        }
    }

    let print_area = if spec.has_print_area {
        let total_orig = spec.rows.len() as u32;
        let first_alive = (1..=total_orig).find_map(|r| orig_to_new[&r].first().copied());
        let last_alive = (1..=total_orig)
            .rev()
            .find_map(|r| orig_to_new[&r].last().copied());
        match (first_alive, last_alive) {
            (Some(s), Some(e)) if s <= e => Some(format!("Sheet1!$A${s}:$D${e}")),
            _ => None,
        }
    } else {
        None
    };

    OracleResult {
        rows: out_rows,
        merges,
        print_area,
    }
}

fn build_template_xlsx(spec: &TemplateSpec) -> Vec<u8> {
    let mut table_orig_rows: [Option<u32>; 3] = [None, None, None];
    let mut header_orig_row: Option<u32> = None;
    let mut footer_orig_row: Option<u32> = None;

    for (idx, row) in spec.rows.iter().enumerate() {
        let r = (idx as u32) + 1;
        match *row {
            SpecRow::Header { .. } => header_orig_row = Some(r),
            SpecRow::TableRow { table_idx, .. } => table_orig_rows[table_idx] = Some(r),
            SpecRow::Footer => footer_orig_row = Some(r),
            SpecRow::SummaryRow { .. } => {}
        }
    }

    let mut sheet_rows_xml = String::new();
    for (idx, row) in spec.rows.iter().enumerate() {
        let r = (idx as u32) + 1;
        sheet_rows_xml.push_str(&format!("<row r=\"{r}\">"));
        match *row {
            SpecRow::Header { title_placeholder } => {
                let text = if title_placeholder {
                    "{{title}}"
                } else {
                    "StaticHeader"
                };
                sheet_rows_xml.push_str(&format!(
                    "<c r=\"A{r}\" t=\"inlineStr\"><is><t>{text}</t></is></c><c r=\"B{r}\"><v>100</v></c>"
                ));
            }
            SpecRow::TableRow {
                table_idx,
                with_rel_formula,
                with_abs_formula,
            } => {
                sheet_rows_xml.push_str(&format!(
                    "<c r=\"A{r}\" t=\"inlineStr\"><is><t>{{{{t{table_idx}.name}}}}</t></is></c>"
                ));
                sheet_rows_xml.push_str(&format!(
                    "<c r=\"B{r}\" t=\"inlineStr\"><is><t>{{{{t{table_idx}.val}}}}</t></is></c>"
                ));
                if with_rel_formula {
                    sheet_rows_xml.push_str(&format!("<c r=\"C{r}\"><f>B{r}+1</f><v>0</v></c>"));
                }
                if with_abs_formula {
                    let hr = header_orig_row.unwrap_or(1);
                    sheet_rows_xml
                        .push_str(&format!("<c r=\"D{r}\"><f>B{r}+$B${hr}</f><v>0</v></c>"));
                }
            }
            SpecRow::SummaryRow {
                sum_table_idx,
                ref_single_table_idx,
            } => {
                let sum_r = table_orig_rows[sum_table_idx].unwrap_or(1);
                let single_r = table_orig_rows[ref_single_table_idx].unwrap_or(1);
                sheet_rows_xml.push_str(&format!(
                    "<c r=\"A{r}\" t=\"inlineStr\"><is><t>Summary</t></is></c>"
                ));
                sheet_rows_xml.push_str(&format!(
                    "<c r=\"B{r}\"><f>SUM(B{sum_r}:B{sum_r})</f><v>0</v></c>"
                ));
                sheet_rows_xml.push_str(&format!("<c r=\"C{r}\"><f>B{single_r}*2</f><v>0</v></c>"));
            }
            SpecRow::Footer => {
                sheet_rows_xml.push_str(&format!(
                    "<c r=\"A{r}\" t=\"inlineStr\"><is><t>{{{{footer}}}}</t></is></c>"
                ));
            }
        }
        sheet_rows_xml.push_str("</row>");
    }

    let mut merge_refs = Vec::new();
    if spec.merge_header {
        if let Some(hr) = header_orig_row {
            merge_refs.push(format!("A{hr}:B{hr}"));
        }
    }
    if spec.merge_footer {
        if let Some(fr) = footer_orig_row {
            merge_refs.push(format!("A{fr}:C{fr}"));
        }
    }
    let merges_xml = if merge_refs.is_empty() {
        String::new()
    } else {
        let items: String = merge_refs
            .iter()
            .map(|r| format!("<mergeCell ref=\"{r}\"/>"))
            .collect();
        format!(
            "<mergeCells count=\"{}\">{items}</mergeCells>",
            merge_refs.len()
        )
    };

    let max_r = spec.rows.len().max(1);
    let sheet_xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
         <dimension ref=\"A1:D{max_r}\"/>\
         <sheetData>{sheet_rows_xml}</sheetData>\
         {merges_xml}\
         </worksheet>"
    );

    let defined_names_xml = if spec.has_print_area {
        format!(
            "<definedNames><definedName name=\"_xlnm.Print_Area\" localSheetId=\"0\">Sheet1!$A$1:$D${max_r}</definedName></definedNames>"
        )
    } else {
        String::new()
    };

    let workbook_xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" \
                   xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
         <sheets><sheet name=\"Sheet1\" sheetId=\"1\" r:id=\"rId1\"/></sheets>\
         {defined_names_xml}\
         </workbook>"
    );

    let content_types = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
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

    let wb_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
        <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
        <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/>\
        </Relationships>";

    let mut cur = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut cur);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, body) in [
            ("[Content_Types].xml", content_types),
            ("_rels/.rels", root_rels),
            ("xl/workbook.xml", &workbook_xml),
            ("xl/_rels/workbook.xml.rels", wb_rels),
            ("xl/worksheets/sheet1.xml", &sheet_xml),
        ] {
            zw.start_file(name, opts).unwrap();
            zw.write_all(body.as_bytes()).unwrap();
        }
        zw.finish().unwrap();
    }
    cur.into_inner()
}

fn verify_opc_and_xml_invariants(xlsx_bytes: &[u8]) -> (String, String) {
    let mut archive =
        ZipArchive::new(Cursor::new(xlsx_bytes)).expect("rendered bytes must be valid zip");
    let mut names = HashSet::new();
    let mut sheet_xml = String::new();
    let mut workbook_xml = String::new();

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        assert!(
            names.insert(name.to_ascii_lowercase()),
            "duplicate zip entry {name}"
        );
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf).unwrap();
        if name.ends_with(".xml") || name.ends_with(".rels") {
            let text = String::from_utf8(buf).expect("xml must be utf-8");
            let mut reader = XmlReader::from_str(&text);
            let mut event_buf = Vec::new();
            loop {
                match reader.read_event_into(&mut event_buf) {
                    Ok(Event::Eof) => break,
                    Ok(_) => {}
                    Err(e) => panic!("malformed XML in {name}: {e}"),
                }
                event_buf.clear();
            }
            if name == "xl/worksheets/sheet1.xml" {
                sheet_xml = text;
            } else if name == "xl/workbook.xml" {
                workbook_xml = text;
            }
        }
    }

    assert!(names.contains("[content_types].xml"));
    assert!(names.contains("_rels/.rels"));
    assert!(names.contains("xl/workbook.xml"));
    assert!(names.contains("xl/worksheets/sheet1.xml"));

    let mut reader = XmlReader::from_str(&sheet_xml);
    let mut buf = Vec::new();
    let mut prev_row: u32 = 0;
    let mut cur_row: Option<u32> = None;
    let mut prev_col: Option<usize> = None;
    let mut min_r = u32::MAX;
    let mut max_r = 0u32;
    let mut min_c = usize::MAX;
    let mut max_c = 0usize;
    let mut dim_ref: Option<String> = None;
    let mut merge_refs: Vec<String> = Vec::new();
    let mut merge_count_attr: Option<usize> = None;

    loop {
        match reader.read_event_into(&mut buf).unwrap() {
            Event::Start(e) | Event::Empty(e) => {
                let tag = e.local_name().as_ref().to_string();
                match tag.as_str() {
                    "dimension" => {
                        for a in e.attributes().flatten() {
                            if a.key.as_ref() == "ref" {
                                dim_ref = Some(a.value.as_ref().to_string());
                            }
                        }
                    }
                    "row" => {
                        for a in e.attributes().flatten() {
                            if a.key.as_ref() == "r" {
                                let r: u32 = a.value.as_ref().parse().unwrap();
                                assert!(
                                    r > prev_row,
                                    "row numbers not strictly ascending: {r} after {prev_row}"
                                );
                                prev_row = r;
                                cur_row = Some(r);
                                prev_col = None;
                            }
                        }
                    }
                    "c" => {
                        for a in e.attributes().flatten() {
                            if a.key.as_ref() == "r" {
                                let cref = a.value.as_ref().to_string();
                                let (col_str, r) = split_cell_ref(&cref).expect("valid cell ref");
                                let c = col_letters_to_index(col_str);
                                if let Some(parent_r) = cur_row {
                                    assert_eq!(
                                        r, parent_r,
                                        "cell {cref} row != parent row {parent_r}"
                                    );
                                }
                                if let Some(pc) = prev_col {
                                    assert!(
                                        c > pc,
                                        "cells in row {r} not strictly ascending: {cref}"
                                    );
                                }
                                prev_col = Some(c);
                                min_r = min_r.min(r);
                                max_r = max_r.max(r);
                                min_c = min_c.min(c);
                                max_c = max_c.max(c);
                            }
                        }
                    }
                    "mergeCells" => {
                        for a in e.attributes().flatten() {
                            if a.key.as_ref() == "count" {
                                merge_count_attr = Some(a.value.as_ref().parse().unwrap());
                            }
                        }
                    }
                    "mergeCell" => {
                        for a in e.attributes().flatten() {
                            if a.key.as_ref() == "ref" {
                                merge_refs.push(a.value.as_ref().to_string());
                            }
                        }
                    }
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    if let Some(count) = merge_count_attr {
        assert_eq!(count, merge_refs.len(), "mergeCells count mismatch");
    }

    if let (Some(dref), true) = (dim_ref, max_r > 0) {
        let (s, e) = dref.split_once(':').unwrap_or((&dref, &dref));
        let (sc, sr) = split_cell_ref(s).expect("valid dim start");
        let (ec, er) = split_cell_ref(e).expect("valid dim end");
        let sc_i = col_letters_to_index(sc);
        let ec_i = col_letters_to_index(ec);
        assert!(
            sr <= min_r && er >= max_r && sc_i <= min_c && ec_i >= max_c,
            "dimension {dref} does not cover ({min_r}..={max_r}, {min_c}..={max_c})"
        );
    }

    (sheet_xml, workbook_xml)
}

fn arb_template_spec() -> impl Strategy<Value = TemplateSpec> {
    (
        1usize..=3,
        prop::collection::vec(0usize..=5, 3),
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
    )
        .prop_map(
            |(
                num_tables,
                counts,
                include_header,
                title_placeholder,
                with_rel,
                with_abs,
                include_summary,
                include_footer,
                merge_header,
                merge_footer,
            )| {
                let mut rows = Vec::new();
                if include_header {
                    rows.push(SpecRow::Header { title_placeholder });
                }
                for t in 0..num_tables {
                    rows.push(SpecRow::TableRow {
                        table_idx: t,
                        with_rel_formula: with_rel,
                        with_abs_formula: with_abs && include_header,
                    });
                    if include_summary {
                        rows.push(SpecRow::SummaryRow {
                            sum_table_idx: t,
                            ref_single_table_idx: 0,
                        });
                    }
                }
                if include_footer {
                    rows.push(SpecRow::Footer);
                }
                TemplateSpec {
                    rows,
                    table_counts: [counts[0], counts[1], counts[2]],
                    merge_header: merge_header && include_header,
                    merge_footer: merge_footer && include_footer,
                    has_print_area: true,
                }
            },
        )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn template_render_matches_naive_2d_grid_oracle(spec in arb_template_spec()) {
        let title = "Report Title";
        let footer = "End Of Report";

        let expected = oracle_eval(&spec, title, footer);
        let template_bytes = build_template_xlsx(&spec);

        let mut scalars = HashMap::new();
        scalars.insert("title".to_string(), TemplateVal::Str(title.to_string()));
        scalars.insert("footer".to_string(), TemplateVal::Str(footer.to_string()));

        let mut tables: HashMap<String, Vec<HashMap<String, TemplateVal>>> = HashMap::new();
        for (t, &count) in spec.table_counts.iter().enumerate() {
            let mut rows = Vec::new();
            for item_i in 0..count {
                let mut row = HashMap::new();
                row.insert("name".to_string(), TemplateVal::Str(format!("t{t}_r{item_i}")));
                row.insert("val".to_string(), TemplateVal::Int(((t as i64) + 1) * 10 + (item_i as i64)));
                rows.push(row);
            }
            tables.insert(format!("t{t}"), rows);
        }

        let rendered = render_template_pure(template_bytes, &scalars, &tables, false)
            .expect("render_template_pure should succeed");

        let (_sheet_xml, workbook_xml) = verify_opc_and_xml_invariants(&rendered);

        let mut wb = open_bytes_pure(rendered, Some("xlsx"), None)
            .expect("rendered xlsx must be readable by calamine");
        let range = wb.worksheet_range("Sheet1").expect("Sheet1 range");
        let formulas = wb.worksheet_formula("Sheet1").expect("Sheet1 formulas");
        let merged = wb.merged_regions_raw("Sheet1").expect("Sheet1 merges");

        for (row_1, cells) in &expected.rows {
            let r0 = row_1 - 1;
            for (c0, expected_cell) in cells {
                let c0_u32 = *c0 as u32;
                match expected_cell {
                    OracleCell::Str(s) => {
                        let actual = range.get_value((r0, c0_u32));
                        prop_assert_eq!(actual, Some(&Data::String(s.clone())),
                            "string cell mismatch at ({}, {})", r0, c0);
                    }
                    OracleCell::Int(n) => {
                        let actual = range.get_value((r0, c0_u32));
                        let ok = match actual {
                            Some(Data::Int(v)) => *v == *n,
                            Some(Data::Float(v)) => (*v - (*n as f64)).abs() < 1e-9,
                            _ => false,
                        };
                        prop_assert!(ok, "int cell mismatch at ({}, {}): expected {}, got {:?}", r0, c0, n, actual);
                    }
                    OracleCell::Formula(f) => {
                        let actual = formulas.get_value((r0, c0_u32)).map(String::as_str);
                        prop_assert_eq!(actual, Some(f.as_str()),
                            "formula mismatch at ({}, {})", r0, c0);
                    }
                }
            }
        }

        let mut actual_merges: Vec<(u32, usize, u32, usize)> = merged
            .iter()
            .map(|d| (d.start.0 + 1, d.start.1 as usize, d.end.0 + 1, d.end.1 as usize))
            .collect();
        actual_merges.sort_unstable();
        let mut expected_merges = expected.merges.clone();
        expected_merges.sort_unstable();
        prop_assert_eq!(actual_merges, expected_merges, "merged regions mismatch");

        if let Some(expected_pa) = expected.print_area {
            prop_assert!(
                workbook_xml.contains(&expected_pa),
                "expected Print_Area {} in workbook.xml: {}",
                expected_pa,
                workbook_xml
            );
        }
    }

    #[test]
    fn col_index_letters_bijection_property(col in 0usize..16_384) {
        let letters = col_index_to_letters(col);
        prop_assert_eq!(col_letters_to_index(&letters), col);
    }

    #[test]
    fn split_cell_ref_roundtrip_property(col in 0usize..16_384, row in 1u32..=1_048_576) {
        let letters = col_index_to_letters(col);
        let cref = format!("{letters}{row}");
        prop_assert_eq!(split_cell_ref(&cref), Some((letters.as_str(), row)));
    }

    #[test]
    fn row_transform_map_monotonicity_and_range_shift(
        counts in prop::collection::vec(0u32..=5, 1..=8),
        r1 in 1u32..=10,
        r2 in 1u32..=10,
    ) {
        let (lo, hi) = if r1 <= r2 { (r1, r2) } else { (r2, r1) };
        let mut map = RowTransformMap::new();
        let mut cur_new = 1u32;
        let mut delta = 0i64;
        for (i, &c) in counts.iter().enumerate() {
            let orig = (i as u32) + 1;
            if c == 0 {
                delta -= 1;
                map.record_deleted(orig, delta);
            } else {
                let first = cur_new;
                let last = cur_new + c - 1;
                delta += i64::from(c) - 1;
                map.record_mapped(orig, first, last, delta);
                cur_new += c;
            }
        }

        if let (Some(s1), Some(s2)) = (map.map_start(lo), map.map_start(hi)) {
            prop_assert!(s1 <= s2);
        }
        if let (Some(e1), Some(e2)) = (map.map_end(lo), map.map_end(hi)) {
            prop_assert!(e1 <= e2);
        }

        let range = format!("A{lo}:C{hi}");
        if let Some(shifted) = shift_a1_range(&range, &map) {
            let (s, e) = shifted.split_once(':').unwrap();
            let (_, sr) = split_cell_ref(s).unwrap();
            let (_, er) = split_cell_ref(e).unwrap();
            prop_assert!(sr <= er);
            prop_assert!((1..=1_048_576).contains(&sr));
            prop_assert!((1..=1_048_576).contains(&er));
        }

        let _ = shift_row_num_checked(lo, delta);
        let _ = rewrite_formula_refs(&format!("SUM(B{lo}:B{hi})+$A$1"), &map, None, None, None);
    }
}
