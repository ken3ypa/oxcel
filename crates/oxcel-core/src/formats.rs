use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Seek};

use quick_xml::escape::unescape;
use quick_xml::events::Event;
use quick_xml::Reader;
use zip::ZipArchive;

use crate::reader::EXCEL_MAX_COL_COUNT;

const MAX_FORMAT_CELLS: usize = 5_000_000;

/// Extracted column-level and cell-level Excel number format codes for one worksheet.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SheetFormats {
    /// 0-indexed column number -> Excel format code (e.g. `"@"`, `"#,##0"`).
    pub columns: BTreeMap<u32, String>,
    /// 0-indexed `(row, col)` -> Excel format code for cells carrying an explicit style index.
    pub cells: BTreeMap<(u32, u32), String>,
}

fn builtin_num_format(id: u32) -> Option<&'static str> {
    match id {
        0 => Some("General"),
        1 => Some("0"),
        2 => Some("0.00"),
        3 => Some("#,##0"),
        4 => Some("#,##0.00"),
        9 => Some("0%"),
        10 => Some("0.00%"),
        11 => Some("0.00E+00"),
        12 => Some("# ?/?"),
        13 => Some("# ??/??"),
        14 => Some("mm-dd-yy"),
        15 => Some("d-mmm-yy"),
        16 => Some("d-mmm"),
        17 => Some("mmm-yy"),
        18 => Some("h:mm AM/PM"),
        19 => Some("h:mm:ss AM/PM"),
        20 => Some("h:mm"),
        21 => Some("h:mm:ss"),
        22 => Some("m/d/yy h:mm"),
        37 => Some("#,##0 ;(#,##0)"),
        38 => Some("#,##0 ;[Red](#,##0)"),
        39 => Some("#,##0.00;(#,##0.00)"),
        40 => Some("#,##0.00;[Red](#,##0.00)"),
        45 => Some("mm:ss"),
        46 => Some("[h]:mm:ss"),
        47 => Some("mmss.0"),
        48 => Some("##0.0E+0"),
        49 => Some("@"),
        _ => None,
    }
}

fn read_zip_text<R: Read + Seek>(archive: &mut ZipArchive<R>, name: &str) -> Option<String> {
    let mut file = archive.by_name(name).ok()?;
    let mut out = String::new();
    file.read_to_string(&mut out).ok()?;
    Some(out)
}

fn normalize_zip_target(target: &str) -> String {
    let trimmed = target.trim_start_matches('/');
    if trimmed.starts_with("xl/") {
        trimmed.to_string()
    } else {
        format!("xl/{trimmed}")
    }
}

fn resolve_sheet_xml_path<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    sheet_name: &str,
) -> Result<Option<String>, String> {
    let Some(wb_xml) = read_zip_text(archive, "xl/workbook.xml") else {
        return Ok(None);
    };
    let mut reader = Reader::from_str(&wb_xml);
    let mut target_rid: Option<String> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == "sheet" => {
                let mut name_val: Option<String> = None;
                let mut rid_val: Option<String> = None;
                for attr in e.attributes().flatten() {
                    match attr.key.local_name().as_ref() {
                        "name" => {
                            if let Ok(v) = unescape(attr.value.as_ref()) {
                                name_val = Some(v.into_owned());
                            }
                        }
                        "id" => {
                            if let Ok(v) = unescape(attr.value.as_ref()) {
                                rid_val = Some(v.into_owned());
                            }
                        }
                        _ => {}
                    }
                }
                if name_val.as_deref() == Some(sheet_name) {
                    target_rid = rid_val;
                    break;
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("Failed to parse xl/workbook.xml: {e}")),
            _ => {}
        }
    }

    let Some(rid) = target_rid else {
        return Err(format!("Worksheet {sheet_name:?} not found"));
    };

    let Some(rels_xml) = read_zip_text(archive, "xl/_rels/workbook.xml.rels") else {
        return Ok(None);
    };
    let mut rel_reader = Reader::from_str(&rels_xml);
    loop {
        match rel_reader.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == "Relationship" => {
                let mut id_val: Option<String> = None;
                let mut target_val: Option<String> = None;
                for attr in e.attributes().flatten() {
                    match attr.key.local_name().as_ref() {
                        "Id" => {
                            if let Ok(v) = unescape(attr.value.as_ref()) {
                                id_val = Some(v.into_owned());
                            }
                        }
                        "Target" => {
                            if let Ok(v) = unescape(attr.value.as_ref()) {
                                target_val = Some(v.into_owned());
                            }
                        }
                        _ => {}
                    }
                }
                if id_val.as_deref() == Some(rid.as_str()) {
                    return Ok(target_val.map(|t| normalize_zip_target(&t)));
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("Failed to parse xl/_rels/workbook.xml.rels: {e}")),
            _ => {}
        }
    }

    Ok(None)
}

fn parse_styles_xf_formats(styles_xml: &str) -> Result<Vec<String>, String> {
    let mut custom_fmts: HashMap<u32, String> = HashMap::new();
    let mut xf_num_fmt_ids: Vec<u32> = Vec::new();
    let mut in_cell_xfs = false;
    let mut reader = Reader::from_str(styles_xml);

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => match e.local_name().as_ref() {
                "cellXfs" => in_cell_xfs = true,
                "numFmt" => {
                    let mut id: Option<u32> = None;
                    let mut code: Option<String> = None;
                    for attr in e.attributes().flatten() {
                        match attr.key.local_name().as_ref() {
                            "numFmtId" => {
                                if let Ok(v) = unescape(attr.value.as_ref()) {
                                    id = v.parse::<u32>().ok();
                                }
                            }
                            "formatCode" => {
                                if let Ok(v) = unescape(attr.value.as_ref()) {
                                    code = Some(v.into_owned());
                                }
                            }
                            _ => {}
                        }
                    }
                    if let (Some(k), Some(v)) = (id, code) {
                        custom_fmts.insert(k, v);
                    }
                }
                "xf" if in_cell_xfs => {
                    let mut num_fmt_id = 0u32;
                    for attr in e.attributes().flatten() {
                        if attr.key.local_name().as_ref() == "numFmtId" {
                            if let Ok(v) = unescape(attr.value.as_ref()) {
                                if let Ok(parsed) = v.parse::<u32>() {
                                    num_fmt_id = parsed;
                                }
                            }
                        }
                    }
                    xf_num_fmt_ids.push(num_fmt_id);
                }
                _ => {}
            },
            Ok(Event::Empty(e)) => match e.local_name().as_ref() {
                "numFmt" => {
                    let mut id: Option<u32> = None;
                    let mut code: Option<String> = None;
                    for attr in e.attributes().flatten() {
                        match attr.key.local_name().as_ref() {
                            "numFmtId" => {
                                if let Ok(v) = unescape(attr.value.as_ref()) {
                                    id = v.parse::<u32>().ok();
                                }
                            }
                            "formatCode" => {
                                if let Ok(v) = unescape(attr.value.as_ref()) {
                                    code = Some(v.into_owned());
                                }
                            }
                            _ => {}
                        }
                    }
                    if let (Some(k), Some(v)) = (id, code) {
                        custom_fmts.insert(k, v);
                    }
                }
                "xf" if in_cell_xfs => {
                    let mut num_fmt_id = 0u32;
                    for attr in e.attributes().flatten() {
                        if attr.key.local_name().as_ref() == "numFmtId" {
                            if let Ok(v) = unescape(attr.value.as_ref()) {
                                if let Ok(parsed) = v.parse::<u32>() {
                                    num_fmt_id = parsed;
                                }
                            }
                        }
                    }
                    xf_num_fmt_ids.push(num_fmt_id);
                }
                _ => {}
            },
            Ok(Event::End(e)) => {
                if e.local_name().as_ref() == "cellXfs" {
                    in_cell_xfs = false;
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("Failed to parse xl/styles.xml: {e}")),
            _ => {}
        }
    }

    let resolved = xf_num_fmt_ids
        .into_iter()
        .map(|id| {
            custom_fmts
                .get(&id)
                .cloned()
                .or_else(|| builtin_num_format(id).map(str::to_string))
                .unwrap_or_else(|| "General".to_string())
        })
        .collect();
    Ok(resolved)
}

fn parse_a1_coords(reference: &str) -> Option<(u32, u32)> {
    let bytes = reference.as_bytes();
    let mut idx = 0usize;
    let mut col: u32 = 0;
    while idx < bytes.len() && bytes[idx].is_ascii_alphabetic() {
        let ch = bytes[idx].to_ascii_uppercase();
        col = col.checked_mul(26)?.checked_add(u32::from(ch - b'A') + 1)?;
        idx += 1;
    }
    if idx == 0 || idx >= bytes.len() {
        return None;
    }
    let row = reference[idx..].parse::<u32>().ok()?;
    if row == 0 || col == 0 {
        return None;
    }
    Some((row - 1, col - 1))
}

/// Extracts column-level and cell-level Excel number formats from an `.xlsx` / `.xlsm` ZIP stream.
pub fn extract_sheet_formats<R: Read + Seek>(
    reader: R,
    sheet_name: &str,
    include_cells: bool,
) -> Result<SheetFormats, String> {
    let Ok(mut archive) = ZipArchive::new(reader) else {
        return Ok(SheetFormats::default());
    };

    let Some(sheet_path) = resolve_sheet_xml_path(&mut archive, sheet_name)? else {
        return Ok(SheetFormats::default());
    };

    let Some(styles_xml) = read_zip_text(&mut archive, "xl/styles.xml") else {
        return Ok(SheetFormats::default());
    };
    let xf_formats = parse_styles_xf_formats(&styles_xml)?;
    if xf_formats.is_empty() {
        return Ok(SheetFormats::default());
    }

    let Some(sheet_xml) = read_zip_text(&mut archive, &sheet_path) else {
        return Ok(SheetFormats::default());
    };

    let mut result = SheetFormats::default();
    let max_col_1based = u32::try_from(EXCEL_MAX_COL_COUNT).unwrap_or(16_384);
    let mut xml_reader = Reader::from_str(&sheet_xml);

    loop {
        match xml_reader.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) => {
                let tag = e.local_name();
                if tag.as_ref() == "col" {
                    let mut min_col: Option<u32> = None;
                    let mut max_col: Option<u32> = None;
                    let mut style_idx: Option<usize> = None;
                    for attr in e.attributes().flatten() {
                        match attr.key.local_name().as_ref() {
                            "min" => {
                                if let Ok(v) = unescape(attr.value.as_ref()) {
                                    min_col = v.parse::<u32>().ok();
                                }
                            }
                            "max" => {
                                if let Ok(v) = unescape(attr.value.as_ref()) {
                                    max_col = v.parse::<u32>().ok();
                                }
                            }
                            "style" => {
                                if let Ok(v) = unescape(attr.value.as_ref()) {
                                    style_idx = v.parse::<usize>().ok();
                                }
                            }
                            _ => {}
                        }
                    }
                    if let (Some(min_c), Some(max_c), Some(s_idx)) = (min_col, max_col, style_idx) {
                        if let Some(fmt) = xf_formats.get(s_idx) {
                            let start = min_c.max(1).min(max_col_1based);
                            let end = max_c.max(start).min(max_col_1based);
                            for c in start..=end {
                                result.columns.insert(c - 1, fmt.clone());
                            }
                        }
                    }
                } else if include_cells && tag.as_ref() == "c" {
                    let mut cell_ref: Option<String> = None;
                    let mut style_idx: Option<usize> = None;
                    for attr in e.attributes().flatten() {
                        match attr.key.local_name().as_ref() {
                            "r" => {
                                if let Ok(v) = unescape(attr.value.as_ref()) {
                                    cell_ref = Some(v.into_owned());
                                }
                            }
                            "s" => {
                                if let Ok(v) = unescape(attr.value.as_ref()) {
                                    style_idx = v.parse::<usize>().ok();
                                }
                            }
                            _ => {}
                        }
                    }
                    if let (Some(r_str), Some(s_idx)) = (cell_ref, style_idx) {
                        if let (Some(coords), Some(fmt)) =
                            (parse_a1_coords(&r_str), xf_formats.get(s_idx))
                        {
                            if result.cells.len() >= MAX_FORMAT_CELLS {
                                return Err(format!(
                                    "cell format count exceeds safety limit ({MAX_FORMAT_CELLS})"
                                ));
                            }
                            result.cells.insert(coords, fmt.clone());
                        }
                    }
                }
            }
            Ok(Event::End(e)) if !include_cells && e.local_name().as_ref() == "cols" => {
                break;
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("Failed to parse {sheet_path}: {e}")),
            _ => {}
        }
    }

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;

    fn build_minimal_xlsx(styles_xml: &str, sheet_xml: &str) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default();
            zw.start_file("xl/workbook.xml", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets>
</workbook>"#,
            )
            .unwrap();
            zw.start_file("xl/_rels/workbook.xml.rels", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
</Relationships>"#,
            )
            .unwrap();
            zw.start_file("xl/styles.xml", opts).unwrap();
            zw.write_all(styles_xml.as_bytes()).unwrap();
            zw.start_file("xl/worksheets/sheet1.xml", opts).unwrap();
            zw.write_all(sheet_xml.as_bytes()).unwrap();
            zw.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn extracts_builtin_and_custom_column_and_cell_formats() {
        let styles = r#"<?xml version="1.0" encoding="UTF-8"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <numFmts count="1">
    <numFmt numFmtId="164" formatCode="yyyy-mm-dd"/>
  </numFmts>
  <cellXfs count="3">
    <xf numFmtId="0"/>
    <xf numFmtId="49"/>
    <xf numFmtId="164"/>
  </cellXfs>
</styleSheet>"#;
        let sheet = r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <cols>
    <col min="2" max="2" width="12" style="1"/>
  </cols>
  <sheetData>
    <row r="1">
      <c r="A1" s="2"><v>46000</v></c>
      <c r="B1" s="1"><v>001</v></c>
    </row>
  </sheetData>
</worksheet>"#;
        let bytes = build_minimal_xlsx(styles, sheet);
        let parsed = extract_sheet_formats(Cursor::new(bytes), "Data", true).unwrap();
        assert_eq!(parsed.columns.get(&1).map(String::as_str), Some("@"));
        assert_eq!(
            parsed.cells.get(&(0, 0)).map(String::as_str),
            Some("yyyy-mm-dd")
        );
        assert_eq!(parsed.cells.get(&(0, 1)).map(String::as_str), Some("@"));
    }
}
