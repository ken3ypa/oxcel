mod formula;
mod ooxml_parts;
mod opc;
mod sheet;
mod value;
pub(crate) mod xml;

use std::collections::{HashMap, HashSet};
use std::io::Cursor;

use magnus::{r_hash::ForEach, Error, RArray, RHash, RString, Ruby, Value};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::error::{file_err, oxcel_err};
use crate::gvl::without_gvl_checked;

use formula::RowTransformMap;
use ooxml_parts::{
    ensure_full_calc_on_load, rewrite_chart_xml, rewrite_comments_xml, rewrite_drawing_xml,
    rewrite_table_xml, rewrite_vml_drawing, rewrite_workbook_defined_names,
    strip_table_part_from_sheet,
};
use opc::{
    normalize_zip_path, parent_dir_of, parse_relationships, parse_workbook_sheet_targets,
    read_entry_bytes_limited, read_entry_string_limited, read_zip_string_by_norm, rels_path_for,
    write_zip_bytes,
};
use sheet::{plan_worksheet, render_planned_worksheet, PlannedSheet};
use value::{parse_shared_strings, value_to_template_val};
use xml::{
    detect_xml_prefix, extract_attr, qname, rewrite_tag_elements, strip_xml_element_containing,
};

pub(crate) use value::TemplateVal;

pub(crate) fn render_template_pure(
    template_bytes: Vec<u8>,
    scalars: &HashMap<String, TemplateVal>,
    tables: &HashMap<String, Vec<HashMap<String, TemplateVal>>>,
    escape_formulas: bool,
) -> Result<Vec<u8>, String> {
    let mut preflight_cursor = Cursor::new(&template_bytes);
    crate::reader::preflight_zip_check(&mut preflight_cursor)?;
    let mut archive = ZipArchive::new(Cursor::new(template_bytes))
        .map_err(|e| format!("Invalid xlsx zip: {e}"))?;

    let mut total_read = 0u64;
    let mut entry_index_by_norm: HashMap<String, (usize, String)> = HashMap::new();
    let mut default_worksheets: Vec<(usize, String, String)> = Vec::new();

    for idx in 0..archive.len() {
        let entry = archive
            .by_index(idx)
            .map_err(|e| format!("Failed reading zip entry {idx}: {e}"))?;
        if entry.is_dir() {
            continue;
        }
        let raw_name = entry
            .name()
            .map_err(|e| format!("Invalid zip entry name at {idx}: {e}"))?
            .into_owned();
        let norm = normalize_zip_path(&raw_name);
        if norm.starts_with("xl/worksheets/") && norm.ends_with(".xml") && !norm.contains("/_rels/")
        {
            default_worksheets.push((idx, raw_name.clone(), norm.clone()));
        }
        entry_index_by_norm.insert(norm, (idx, raw_name));
    }

    let mut workbook_norm = "xl/workbook.xml".to_string();
    if let Some(root_rels_xml) = read_zip_string_by_norm(
        &mut archive,
        &entry_index_by_norm,
        "_rels/.rels",
        &mut total_read,
    )? {
        for rel in parse_relationships(&root_rels_xml, "") {
            if !rel.external && rel.rel_type.ends_with("/officeDocument") {
                workbook_norm = rel.target;
                break;
            }
        }
    }

    let wb_dir = parent_dir_of(&workbook_norm).to_string();
    let wb_rels_norm = rels_path_for(&workbook_norm);

    let workbook_xml_orig = read_zip_string_by_norm(
        &mut archive,
        &entry_index_by_norm,
        &workbook_norm,
        &mut total_read,
    )?;

    let rels_xml_orig = read_zip_string_by_norm(
        &mut archive,
        &entry_index_by_norm,
        &wb_rels_norm,
        &mut total_read,
    )?;

    let wb_rels = rels_xml_orig
        .as_deref()
        .map(|xml| parse_relationships(xml, &wb_dir))
        .unwrap_or_default();

    let shared_strings_norm = wb_rels
        .iter()
        .find(|r| !r.external && r.rel_type.ends_with("/sharedStrings"))
        .map(|r| r.target.clone())
        .unwrap_or_else(|| "xl/sharedstrings.xml".to_string());

    let mut calc_chain_norms: HashSet<String> = HashSet::new();
    calc_chain_norms.insert("xl/calcchain.xml".to_string());
    for rel in &wb_rels {
        if !rel.external && rel.rel_type.ends_with("/calcChain") {
            calc_chain_norms.insert(rel.target.clone());
        }
    }

    let shared_strings = match read_zip_string_by_norm(
        &mut archive,
        &entry_index_by_norm,
        &shared_strings_norm,
        &mut total_read,
    )? {
        Some(ss_xml) => parse_shared_strings(&ss_xml),
        None => Vec::new(),
    };

    let sheet_targets = match &workbook_xml_orig {
        Some(wb) if !wb_rels.is_empty() => parse_workbook_sheet_targets(wb, &wb_rels),
        _ => Vec::new(),
    };

    let mut sheet_name_by_norm: HashMap<String, String> = HashMap::new();
    let mut worksheet_indices: Vec<(usize, String, String)> = default_worksheets;
    let mut seen_sheet_norms: HashSet<String> = worksheet_indices
        .iter()
        .map(|(_, _, norm)| norm.clone())
        .collect();
    for (sheet_name, target_opt) in &sheet_targets {
        if let Some(target) = target_opt {
            sheet_name_by_norm.insert(target.clone(), sheet_name.to_lowercase());
            if !seen_sheet_norms.contains(target) {
                if let Some(&(idx, ref raw_name)) = entry_index_by_norm.get(target) {
                    worksheet_indices.push((idx, raw_name.clone(), target.clone()));
                    seen_sheet_norms.insert(target.clone());
                }
            }
        }
    }

    let mut raw_sheets: Vec<(String, String)> = Vec::with_capacity(worksheet_indices.len());
    for (idx, raw_name, norm) in worksheet_indices {
        let entry = archive
            .by_index(idx)
            .map_err(|e| format!("Failed reading zip entry {idx}: {e}"))?;
        let sheet_xml = read_entry_string_limited(entry, &raw_name, &mut total_read)?;
        raw_sheets.push((norm, sheet_xml));
    }

    let mut planned_sheets: Vec<(&str, Option<PlannedSheet<'_>>)> =
        Vec::with_capacity(raw_sheets.len());
    for (norm, sheet_xml) in &raw_sheets {
        let planned = plan_worksheet(sheet_xml, &shared_strings, tables)?;
        planned_sheets.push((norm.as_str(), planned));
    }

    let mut sheet_row_maps_by_name: HashMap<String, &RowTransformMap> = HashMap::new();
    let mut sheet_row_maps_by_path: HashMap<String, &RowTransformMap> = HashMap::new();
    for (norm, planned_opt) in &planned_sheets {
        if let Some(planned) = planned_opt {
            sheet_row_maps_by_path.insert((*norm).to_string(), &planned.row_map);
            if let Some(name_lower) = sheet_name_by_norm.get(*norm) {
                sheet_row_maps_by_name.insert(name_lower.clone(), &planned.row_map);
            }
        }
    }

    let mut transformed_parts: HashMap<String, String> = HashMap::new();
    let mut removed_parts: HashSet<String> = HashSet::new();
    for (norm, planned_opt) in &planned_sheets {
        if let Some(planned) = planned_opt {
            let cur_name_lower = sheet_name_by_norm.get(*norm).map(String::as_str);
            let transformed = render_planned_worksheet(
                planned,
                &shared_strings,
                scalars,
                tables,
                cur_name_lower,
                &sheet_row_maps_by_name,
                escape_formulas,
            );
            transformed_parts.insert((*norm).to_string(), transformed);
        }
    }

    let empty_map = RowTransformMap::new();
    let mut chart_norms: HashSet<String> = HashSet::new();
    for (sheet_norm, _) in &raw_sheets {
        let row_map = sheet_row_maps_by_path
            .get(sheet_norm)
            .copied()
            .unwrap_or(&empty_map);
        let ws_rels_norm = rels_path_for(sheet_norm);
        let Some(mut ws_rels_xml) = read_zip_string_by_norm(
            &mut archive,
            &entry_index_by_norm,
            &ws_rels_norm,
            &mut total_read,
        )?
        else {
            continue;
        };
        let mut ws_rels_modified = false;
        let ws_dir = parent_dir_of(sheet_norm);
        for rel in parse_relationships(&ws_rels_xml, ws_dir) {
            if rel.external {
                continue;
            }
            if rel.rel_type.ends_with("/drawing") {
                if row_map.has_shifts() {
                    if let Some(d_xml) = read_zip_string_by_norm(
                        &mut archive,
                        &entry_index_by_norm,
                        &rel.target,
                        &mut total_read,
                    )? {
                        transformed_parts
                            .insert(rel.target.clone(), rewrite_drawing_xml(&d_xml, row_map));
                    }
                }
                let draw_rels_norm = rels_path_for(&rel.target);
                if let Some(dr_xml) = read_zip_string_by_norm(
                    &mut archive,
                    &entry_index_by_norm,
                    &draw_rels_norm,
                    &mut total_read,
                )? {
                    let draw_dir = parent_dir_of(&rel.target);
                    for drel in parse_relationships(&dr_xml, draw_dir) {
                        if !drel.external && drel.rel_type.ends_with("/chart") {
                            chart_norms.insert(drel.target);
                        }
                    }
                }
            } else if row_map.has_shifts() {
                if rel.rel_type.ends_with("/table") {
                    if let Some(t_xml) = read_zip_string_by_norm(
                        &mut archive,
                        &entry_index_by_norm,
                        &rel.target,
                        &mut total_read,
                    )? {
                        if let Some(rewritten_table) = rewrite_table_xml(&t_xml, row_map) {
                            transformed_parts.insert(rel.target.clone(), rewritten_table);
                        } else {
                            removed_parts.insert(rel.target.clone());
                            if let Some(sheet_xml_mut) = transformed_parts.get_mut(sheet_norm) {
                                *sheet_xml_mut =
                                    strip_table_part_from_sheet(sheet_xml_mut, &rel.id);
                            }
                            let rel_prefix = detect_xml_prefix(&ws_rels_xml, "Relationship")
                                .map(|(p, _)| p)
                                .unwrap_or("");
                            let rel_tag = qname(rel_prefix, "Relationship");
                            let rel_close = format!("</{rel_tag}>");
                            ws_rels_xml = rewrite_tag_elements(
                                &ws_rels_xml,
                                &rel_tag,
                                |open_tag, body_opt| {
                                    if extract_attr(open_tag, "Id") == Some(rel.id.as_str()) {
                                        return None;
                                    }
                                    Some(match body_opt {
                                        Some(body) => format!("{open_tag}{body}{rel_close}"),
                                        None => open_tag.to_string(),
                                    })
                                },
                            );
                            ws_rels_modified = true;
                        }
                    }
                } else if rel.rel_type.ends_with("/comments") {
                    if let Some(c_xml) = read_zip_string_by_norm(
                        &mut archive,
                        &entry_index_by_norm,
                        &rel.target,
                        &mut total_read,
                    )? {
                        transformed_parts.insert(
                            rel.target.clone(),
                            rewrite_comments_xml(&c_xml, row_map, "comment"),
                        );
                    }
                } else if rel.rel_type.ends_with("/threadedComment") {
                    if let Some(c_xml) = read_zip_string_by_norm(
                        &mut archive,
                        &entry_index_by_norm,
                        &rel.target,
                        &mut total_read,
                    )? {
                        transformed_parts.insert(
                            rel.target.clone(),
                            rewrite_comments_xml(&c_xml, row_map, "threadedComment"),
                        );
                    }
                } else if rel.rel_type.ends_with("/vmlDrawing") {
                    if let Some(v_xml) = read_zip_string_by_norm(
                        &mut archive,
                        &entry_index_by_norm,
                        &rel.target,
                        &mut total_read,
                    )? {
                        transformed_parts
                            .insert(rel.target.clone(), rewrite_vml_drawing(&v_xml, row_map));
                    }
                }
            }
        }
        if ws_rels_modified {
            transformed_parts.insert(ws_rels_norm, ws_rels_xml);
        }
    }

    if sheet_row_maps_by_name.values().any(|rm| rm.has_shifts()) {
        for chart_norm in chart_norms {
            if let Some(ch_xml) = read_zip_string_by_norm(
                &mut archive,
                &entry_index_by_norm,
                &chart_norm,
                &mut total_read,
            )? {
                transformed_parts.insert(
                    chart_norm,
                    rewrite_chart_xml(&ch_xml, &sheet_row_maps_by_name),
                );
            }
        }
    }

    let calc_chain_needles: Vec<String> = calc_chain_norms
        .iter()
        .map(|p| p.rsplit('/').next().unwrap_or(p.as_str()).to_string())
        .collect();

    let mut out_cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut out_cursor);
        for idx in 0..archive.len() {
            let entry = archive
                .by_index(idx)
                .map_err(|e| format!("Failed reading zip entry {idx}: {e}"))?;
            let name = entry
                .name()
                .map_err(|e| format!("Invalid zip entry name at {idx}: {e}"))?
                .into_owned();
            let norm = normalize_zip_path(&name);
            let method = match entry.compression() {
                CompressionMethod::Stored => CompressionMethod::Stored,
                _ => CompressionMethod::Deflated,
            };
            let options = SimpleFileOptions::default().compression_method(method);

            if entry.is_dir() {
                writer
                    .add_directory(&name, options)
                    .map_err(|e| format!("Failed writing directory {name}: {e}"))?;
                continue;
            }

            if calc_chain_norms.contains(&norm) || removed_parts.contains(&norm) {
                continue;
            }

            if norm == "[content_types].xml" {
                let mut cleaned = read_entry_string_limited(entry, &name, &mut total_read)?;
                let ct_prefix = detect_xml_prefix(&cleaned, "Override")
                    .map(|(p, _)| p)
                    .unwrap_or("");
                let override_tag = qname(ct_prefix, "Override");
                for needle in &calc_chain_needles {
                    cleaned = strip_xml_element_containing(&cleaned, &override_tag, needle);
                }
                for removed in &removed_parts {
                    cleaned = strip_xml_element_containing(
                        &cleaned,
                        &override_tag,
                        &format!("/{removed}"),
                    );
                }
                write_zip_bytes(&mut writer, &name, options, cleaned.as_bytes())?;
                continue;
            }

            if norm == wb_rels_norm {
                let mut cleaned = match rels_xml_orig.as_deref() {
                    Some(existing) => existing.to_string(),
                    None => read_entry_string_limited(entry, &name, &mut total_read)?,
                };
                let rel_prefix = detect_xml_prefix(&cleaned, "Relationship")
                    .map(|(p, _)| p)
                    .unwrap_or("");
                let rel_tag = qname(rel_prefix, "Relationship");
                for needle in &calc_chain_needles {
                    cleaned = strip_xml_element_containing(&cleaned, &rel_tag, needle);
                }
                cleaned = strip_xml_element_containing(&cleaned, &rel_tag, "/calcChain");
                write_zip_bytes(&mut writer, &name, options, cleaned.as_bytes())?;
                continue;
            }

            if norm == workbook_norm {
                let xml = match workbook_xml_orig.as_deref() {
                    Some(existing) => existing.to_string(),
                    None => read_entry_string_limited(entry, &name, &mut total_read)?,
                };
                let rewritten = ensure_full_calc_on_load(&rewrite_workbook_defined_names(
                    &xml,
                    &sheet_targets,
                    &sheet_row_maps_by_path,
                    &sheet_row_maps_by_name,
                ));
                write_zip_bytes(&mut writer, &name, options, rewritten.as_bytes())?;
                continue;
            }

            if let Some(transformed) = transformed_parts.get(&norm) {
                write_zip_bytes(&mut writer, &name, options, transformed.as_bytes())?;
            } else {
                let raw = read_entry_bytes_limited(entry, &name, &mut total_read)?;
                write_zip_bytes(&mut writer, &name, options, &raw)?;
            }
        }
        writer
            .finish()
            .map_err(|e| format!("Failed finalizing template zip: {e}"))?;
    }

    Ok(out_cursor.into_inner())
}

pub fn render_template_bytes(
    ruby: &Ruby,
    template_bytes: RString,
    scalars_hash: RHash,
    tables_hash: RHash,
    escape_formulas: bool,
) -> Result<RString, Error> {
    // SAFETY: We hold Ruby's GVL and immediately copy the bytes into an owned Vec<u8>.
    let raw_bytes = unsafe { template_bytes.as_slice().to_vec() };

    let mut scalars: HashMap<String, TemplateVal> = HashMap::new();
    scalars_hash.foreach(|k: String, v: Value| {
        scalars.insert(k, value_to_template_val(ruby, v)?);
        Ok(ForEach::Continue)
    })?;

    let mut tables: HashMap<String, Vec<HashMap<String, TemplateVal>>> = HashMap::new();
    tables_hash.foreach(|table_name: String, rows_val: Value| {
        let rows_arr = RArray::from_value(rows_val).ok_or_else(|| {
            Error::new(
                ruby.exception_type_error(),
                format!("template table {table_name:?} must be an Array of Hashes"),
            )
        })?;
        let mut parsed_rows = Vec::with_capacity(rows_arr.len());
        for row_val in rows_arr {
            let row_hash = RHash::from_value(row_val).ok_or_else(|| {
                Error::new(
                    ruby.exception_type_error(),
                    format!("each row in template table {table_name:?} must be a Hash"),
                )
            })?;
            let mut row_map = HashMap::new();
            row_hash.foreach(|col_k: String, col_v: Value| {
                row_map.insert(col_k, value_to_template_val(ruby, col_v)?);
                Ok(ForEach::Continue)
            })?;
            parsed_rows.push(row_map);
        }
        tables.insert(table_name, parsed_rows);
        Ok(ForEach::Continue)
    })?;

    let output = without_gvl_checked(ruby, move || {
        render_template_pure(raw_bytes, &scalars, &tables, escape_formulas)
    })?
    .map_err(|msg| {
        if msg.starts_with("Invalid xlsx zip") {
            file_err(ruby, msg)
        } else {
            oxcel_err(ruby, msg)
        }
    })?;

    Ok(ruby.str_from_slice(&output))
}
