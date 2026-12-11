use std::collections::HashMap;

use super::formula::{
    rewrite_formula_refs, shift_a1_range, shift_row_num, shift_space_separated_ranges,
    split_cell_ref, split_outside_single_quotes, RowTransformMap,
};
use super::xml::{
    detect_xml_prefix, extract_attr, find_attr_span, find_close_tag, find_next_tag, find_tag_end,
    qname, replace_attr_value, rewrite_container_children, rewrite_tag_body, rewrite_tag_elements,
    unwrap_cdata, upsert_attr, xml_escape_text, xml_unescape,
};

fn rewrite_inner_formula_tags(
    xml: &str,
    tag_name: &str,
    row_map: &RowTransformMap,
    current_sheet_lower: Option<&str>,
    all_sheet_maps: &HashMap<String, &RowTransformMap>,
) -> String {
    rewrite_tag_body(xml, tag_name, |body| {
        let raw_expr = unwrap_cdata(body);
        let rewritten = rewrite_formula_refs(
            &raw_expr,
            row_map,
            current_sheet_lower,
            Some(all_sheet_maps),
            None,
        );
        Some(xml_escape_text(&rewritten))
    })
}

fn rewrite_tag_attr_ranges(
    xml: &str,
    tag_name: &str,
    attr_name: &str,
    row_map: &RowTransformMap,
) -> String {
    if row_map.is_empty() || !row_map.has_shifts() {
        return xml.to_string();
    }
    let close_tag = format!("</{tag_name}>");
    rewrite_tag_elements(xml, tag_name, |open_tag, body_opt| {
        let updated_open = if let Some(raw_ranges) = extract_attr(open_tag, attr_name) {
            let joined = shift_space_separated_ranges(raw_ranges, row_map)?;
            replace_attr_value(open_tag, attr_name, &joined)
        } else {
            open_tag.to_string()
        };
        Some(match body_opt {
            Some(body) => format!("{updated_open}{body}{close_tag}"),
            None => updated_open,
        })
    })
}

pub(super) fn rewrite_dimension(
    head_xml: &str,
    max_row: u32,
    has_shifts: bool,
    prefix: &str,
) -> String {
    if max_row == 0 {
        return head_xml.to_string();
    }
    let dim_tag_name = qname(prefix, "dimension");
    let dim_prefix = format!("<{dim_tag_name}");
    let mut search_from = 0;
    let dim_start = loop {
        let Some(rel) = head_xml[search_from..].find(&dim_prefix) else {
            return head_xml.to_string();
        };
        let pos = search_from + rel;
        let next_b = head_xml.as_bytes().get(pos + dim_prefix.len()).copied();
        if matches!(next_b, Some(b' ' | b'\t' | b'\n' | b'\r')) {
            break pos;
        }
        search_from = pos + dim_prefix.len();
    };
    let Some(open_end_rel) = head_xml[dim_start..].find('>') else {
        return head_xml.to_string();
    };
    let open_end = dim_start + open_end_rel;
    let open_tag = &head_xml[dim_start..=open_end];
    let elem_end = if open_tag.ends_with("/>") {
        open_end + 1
    } else {
        let close_tag = format!("</{dim_tag_name}>");
        let Some(close_rel) = head_xml[open_end + 1..].find(&close_tag) else {
            return head_xml.to_string();
        };
        open_end + 1 + close_rel + close_tag.len()
    };
    let Some(ref_val) = extract_attr(open_tag, "ref") else {
        return head_xml.to_string();
    };
    let updated_ref = if let Some((left, right)) = ref_val.split_once(':') {
        if let Some((col, old_r)) = split_cell_ref(right) {
            let left_r = split_cell_ref(left).map(|(_, r)| r).unwrap_or(1);
            let new_r = if has_shifts {
                max_row.max(left_r)
            } else {
                old_r.max(max_row)
            };
            format!("{left}:{col}{new_r}")
        } else {
            return head_xml.to_string();
        }
    } else if let Some((col, old_r)) = split_cell_ref(ref_val) {
        let new_r = if has_shifts {
            max_row.max(old_r)
        } else {
            old_r.max(max_row)
        };
        if new_r == old_r {
            ref_val.to_string()
        } else {
            format!("{ref_val}:{col}{new_r}")
        }
    } else {
        return head_xml.to_string();
    };

    let mut out = String::with_capacity(head_xml.len() + 16);
    out.push_str(&head_xml[..dim_start]);
    out.push_str(&format!("<{dim_tag_name} ref=\"{updated_ref}\"/>"));
    out.push_str(&head_xml[elem_end..]);
    out
}

pub(super) fn rewrite_merge_cells(
    tail_xml: &str,
    row_map: &RowTransformMap,
    prefix: &str,
) -> String {
    let mc_tag = qname(prefix, "mergeCells");
    let mc_item_tag = qname(prefix, "mergeCell");
    rewrite_container_children(
        tail_xml,
        &mc_tag,
        &mc_item_tag,
        |elem, new_merges| {
            let Some(ref_val) = extract_attr(elem, "ref") else {
                return;
            };
            let Some((left_ref, right_ref)) = ref_val.split_once(':') else {
                new_merges.push(elem.to_string());
                return;
            };
            let (Some((c1, r1)), Some((c2, r2))) =
                (split_cell_ref(left_ref), split_cell_ref(right_ref))
            else {
                new_merges.push(elem.to_string());
                return;
            };

            if r1 == r2 {
                if let Some(&(first_new, last_new)) = row_map.mapped.get(&r1) {
                    for r in first_new..=last_new {
                        new_merges.push(format!("<{mc_item_tag} ref=\"{c1}{r}:{c2}{r}\"/>"));
                    }
                } else if !row_map.deleted.contains(&r1) {
                    let shifted = shift_row_num(r1, row_map.delta_before(r1));
                    new_merges.push(format!(
                        "<{mc_item_tag} ref=\"{c1}{shifted}:{c2}{shifted}\"/>"
                    ));
                }
            } else if let (Some(new_r1), Some(new_r2)) =
                (row_map.map_start(r1), row_map.map_end(r2))
            {
                if new_r2 >= new_r1 && !(c1 == c2 && new_r1 == new_r2) {
                    new_merges.push(format!(
                        "<{mc_item_tag} ref=\"{c1}{new_r1}:{c2}{new_r2}\"/>"
                    ));
                }
            }
        },
        |_, kept| format!("<{mc_tag} count=\"{}\">", kept.len()),
    )
}

pub(super) fn rewrite_auto_filter(xml: &str, row_map: &RowTransformMap, prefix: &str) -> String {
    if !row_map.has_shifts() {
        return xml.to_string();
    }
    let af_tag = qname(prefix, "autoFilter");
    let ss_tag = qname(prefix, "sortState");
    let sc_tag = qname(prefix, "sortCondition");
    let updated = rewrite_tag_attr_ranges(xml, &af_tag, "ref", row_map);
    let updated = rewrite_tag_attr_ranges(&updated, &ss_tag, "ref", row_map);
    rewrite_tag_attr_ranges(&updated, &sc_tag, "ref", row_map)
}

pub(super) fn rewrite_conditional_formattings(
    xml: &str,
    row_map: &RowTransformMap,
    current_sheet_lower: Option<&str>,
    all_sheet_maps: &HashMap<String, &RowTransformMap>,
    prefix: &str,
) -> String {
    let any_shifts = row_map.has_shifts() || all_sheet_maps.values().any(|rm| rm.has_shifts());
    if !any_shifts {
        return xml.to_string();
    }
    let cf_tag = qname(prefix, "conditionalFormatting");
    let cf_close = format!("</{cf_tag}>");
    let formula_tag = qname(prefix, "formula");
    rewrite_tag_elements(xml, &cf_tag, |open_tag, body_opt| {
        let updated_open = if let Some(raw_sqref) = extract_attr(open_tag, "sqref") {
            let joined = shift_space_separated_ranges(raw_sqref, row_map)?;
            replace_attr_value(open_tag, "sqref", &joined)
        } else {
            open_tag.to_string()
        };
        Some(match body_opt {
            Some(body) => {
                let updated_body = rewrite_inner_formula_tags(
                    body,
                    &formula_tag,
                    row_map,
                    current_sheet_lower,
                    all_sheet_maps,
                );
                format!("{updated_open}{updated_body}{cf_close}")
            }
            None => updated_open,
        })
    })
}

pub(super) fn rewrite_data_validations(
    xml: &str,
    row_map: &RowTransformMap,
    current_sheet_lower: Option<&str>,
    all_sheet_maps: &HashMap<String, &RowTransformMap>,
    prefix: &str,
) -> String {
    let any_shifts = row_map.has_shifts() || all_sheet_maps.values().any(|rm| rm.has_shifts());
    if !any_shifts {
        return xml.to_string();
    }
    let dvs_tag = qname(prefix, "dataValidations");
    let dv_tag = qname(prefix, "dataValidation");
    let dv_close = format!("</{dv_tag}>");
    let f1_tag = qname(prefix, "formula1");
    let f2_tag = qname(prefix, "formula2");
    rewrite_container_children(
        xml,
        &dvs_tag,
        &dv_tag,
        |elem, kept| {
            let Some(dv_open_end) = find_tag_end(elem, 0) else {
                return;
            };
            let dv_open = &elem[..=dv_open_end];
            let shifted_open = if let Some(raw_sqref) = extract_attr(dv_open, "sqref") {
                let Some(joined) = shift_space_separated_ranges(raw_sqref, row_map) else {
                    return;
                };
                replace_attr_value(dv_open, "sqref", &joined)
            } else {
                dv_open.to_string()
            };
            if dv_open.ends_with("/>") {
                kept.push(shifted_open);
            } else if let Some(dv_close_pos) = find_close_tag(elem, dv_open_end + 1, &dv_close) {
                let inner = &elem[dv_open_end + 1..dv_close_pos];
                let inner = rewrite_inner_formula_tags(
                    inner,
                    &f1_tag,
                    row_map,
                    current_sheet_lower,
                    all_sheet_maps,
                );
                let inner = rewrite_inner_formula_tags(
                    &inner,
                    &f2_tag,
                    row_map,
                    current_sheet_lower,
                    all_sheet_maps,
                );
                kept.push(format!("{shifted_open}{inner}{dv_close}"));
            } else {
                kept.push(elem.to_string());
            }
        },
        |container_open, kept| {
            if find_attr_span(container_open, "count").is_some() {
                replace_attr_value(container_open, "count", &kept.len().to_string())
            } else {
                container_open.to_string()
            }
        },
    )
}

pub(super) fn rewrite_hyperlinks(
    xml: &str,
    row_map: &RowTransformMap,
    current_sheet_lower: Option<&str>,
    all_sheet_maps: &HashMap<String, &RowTransformMap>,
    prefix: &str,
) -> String {
    let any_shifts = row_map.has_shifts() || all_sheet_maps.values().any(|rm| rm.has_shifts());
    if !any_shifts {
        return xml.to_string();
    }
    let hs_tag = qname(prefix, "hyperlinks");
    let h_tag = qname(prefix, "hyperlink");
    rewrite_container_children(
        xml,
        &hs_tag,
        &h_tag,
        |elem, kept| {
            let Some(h_open_end) = find_tag_end(elem, 0) else {
                return;
            };
            let h_open = &elem[..=h_open_end];
            let mut updated_open = if let Some(raw_ref) = extract_attr(h_open, "ref") {
                let Some(joined) = shift_space_separated_ranges(raw_ref, row_map) else {
                    return;
                };
                replace_attr_value(h_open, "ref", &joined)
            } else {
                h_open.to_string()
            };
            if let Some(raw_loc) = extract_attr(&updated_open, "location").map(str::to_string) {
                let unescaped_loc = xml_unescape(&raw_loc);
                let shifted_loc = rewrite_formula_refs(
                    &unescaped_loc,
                    row_map,
                    current_sheet_lower,
                    Some(all_sheet_maps),
                    None,
                );
                if shifted_loc != unescaped_loc {
                    updated_open = replace_attr_value(
                        &updated_open,
                        "location",
                        &xml_escape_text(&shifted_loc),
                    );
                }
            }
            updated_open.push_str(&elem[h_open_end + 1..]);
            kept.push(updated_open);
        },
        |container_open, _| container_open.to_string(),
    )
}

pub(super) fn rewrite_row_breaks(xml: &str, row_map: &RowTransformMap, prefix: &str) -> String {
    if !row_map.has_shifts() {
        return xml.to_string();
    }
    let rb_tag = qname(prefix, "rowBreaks");
    let brk_tag = qname(prefix, "brk");
    rewrite_container_children(
        xml,
        &rb_tag,
        &brk_tag,
        |elem, kept| {
            let Some(b_open_end) = find_tag_end(elem, 0) else {
                return;
            };
            let b_open = &elem[..=b_open_end];
            if let Some(raw_id) = extract_attr(b_open, "id") {
                if let Ok(orig_id) = raw_id.parse::<u32>() {
                    if orig_id >= 1 {
                        let Some(new_id) = row_map.map_end(orig_id) else {
                            return;
                        };
                        let mut item = replace_attr_value(b_open, "id", &new_id.to_string());
                        item.push_str(&elem[b_open_end + 1..]);
                        kept.push(item);
                        return;
                    }
                }
            }
            kept.push(elem.to_string());
        },
        |container_open, kept| {
            let mut updated_open = if find_attr_span(container_open, "count").is_some() {
                replace_attr_value(container_open, "count", &kept.len().to_string())
            } else {
                container_open.to_string()
            };
            if find_attr_span(&updated_open, "manualBreakCount").is_some() {
                let manual_count = kept
                    .iter()
                    .filter(|item| {
                        find_tag_end(item, 0)
                            .is_some_and(|e| extract_attr(&item[..=e], "man") == Some("1"))
                    })
                    .count();
                updated_open = replace_attr_value(
                    &updated_open,
                    "manualBreakCount",
                    &manual_count.to_string(),
                );
            }
            updated_open
        },
    )
}

pub(super) fn rewrite_x14_extensions(
    xml: &str,
    row_map: &RowTransformMap,
    current_sheet_lower: Option<&str>,
    all_sheet_maps: &HashMap<String, &RowTransformMap>,
) -> String {
    let any_shifts = row_map.has_shifts() || all_sheet_maps.values().any(|rm| rm.has_shifts());
    if !any_shifts || (!xml.contains("xm:sqref") && !xml.contains("xm:f")) {
        return xml.to_string();
    }
    let mut updated =
        rewrite_inner_formula_tags(xml, "xm:f", row_map, current_sheet_lower, all_sheet_maps);
    if row_map.has_shifts() && updated.contains("xm:sqref") {
        updated = rewrite_tag_body(&updated, "xm:sqref", |body| {
            let raw_sqref = xml_unescape(body);
            shift_space_separated_ranges(&raw_sqref, row_map).map(|j| xml_escape_text(&j))
        });
    }
    updated
}

pub(super) fn ensure_full_calc_on_load(workbook_xml: &str) -> String {
    if let Some((_, calc_start)) = detect_xml_prefix(workbook_xml, "calcPr") {
        let Some(open_end) = find_tag_end(workbook_xml, calc_start) else {
            return workbook_xml.to_string();
        };
        let open_tag = &workbook_xml[calc_start..=open_end];
        let updated_tag = upsert_attr(open_tag, "fullCalcOnLoad", "1");
        let mut out = String::with_capacity(workbook_xml.len() + 24);
        out.push_str(&workbook_xml[..calc_start]);
        out.push_str(&updated_tag);
        out.push_str(&workbook_xml[open_end + 1..]);
        return out;
    }

    let wb_prefix = detect_xml_prefix(workbook_xml, "workbook")
        .map(|(p, _)| p)
        .unwrap_or("");
    let calc_elem = format!("<{} fullCalcOnLoad=\"1\"/>", qname(wb_prefix, "calcPr"));
    let wb_close = format!("</{}>", qname(wb_prefix, "workbook"));
    let insert_at = detect_xml_prefix(workbook_xml, "extLst")
        .map(|(_, p)| p)
        .or_else(|| detect_xml_prefix(workbook_xml, "fileRecoveryPr").map(|(_, p)| p))
        .or_else(|| find_close_tag(workbook_xml, 0, &wb_close));
    if let Some(pos) = insert_at {
        let mut out = String::with_capacity(workbook_xml.len() + calc_elem.len());
        out.push_str(&workbook_xml[..pos]);
        out.push_str(&calc_elem);
        out.push_str(&workbook_xml[pos..]);
        return out;
    }
    workbook_xml.to_string()
}

pub(super) fn rewrite_workbook_defined_names(
    workbook_xml: &str,
    sheets: &[(String, Option<String>)],
    sheet_row_maps_by_path: &HashMap<String, &RowTransformMap>,
    sheet_row_maps_by_name: &HashMap<String, &RowTransformMap>,
) -> String {
    let any_shifts = sheet_row_maps_by_path.values().any(|rm| rm.has_shifts());
    if !any_shifts {
        return workbook_xml.to_string();
    }
    let Some((wb_prefix, _)) = detect_xml_prefix(workbook_xml, "definedName") else {
        return workbook_xml.to_string();
    };
    let dn_tag = qname(wb_prefix, "definedName");
    let close_tag = format!("</{dn_tag}>");
    let empty_map = RowTransformMap::new();

    rewrite_tag_elements(workbook_xml, &dn_tag, |open_tag, body_opt| {
        let Some(body) = body_opt else {
            return Some(open_tag.to_string());
        };
        let dn_name = extract_attr(open_tag, "name");
        let local_sheet_id =
            extract_attr(open_tag, "localSheetId").and_then(|s| s.parse::<usize>().ok());
        let unescaped_body = unwrap_cdata(body);

        if matches!(
            dn_name,
            Some("_xlnm.Print_Area" | "_xlnm.Print_Titles" | "_xlnm._FilterDatabase")
        ) {
            let mut updated_parts = Vec::new();
            for part in split_outside_single_quotes(&unescaped_body, ',') {
                let trimmed = part.trim();
                if let Some((sheet_prefix, range_part)) = trimmed.rsplit_once('!') {
                    let clean_name = sheet_prefix
                        .strip_prefix('\'')
                        .and_then(|s| s.strip_suffix('\''))
                        .map(|s| s.replace("''", "'"))
                        .unwrap_or_else(|| sheet_prefix.to_string());
                    let clean_lower = clean_name.to_lowercase();
                    let target_path = local_sheet_id
                        .and_then(|idx| sheets.get(idx))
                        .and_then(|(_, path)| path.as_ref())
                        .or_else(|| {
                            sheets
                                .iter()
                                .find(|(name, _)| name.to_lowercase() == clean_lower)
                                .and_then(|(_, path)| path.as_ref())
                        });
                    if let Some(&row_map) = target_path.and_then(|p| sheet_row_maps_by_path.get(p))
                    {
                        if let Some(shifted_range) = shift_a1_range(range_part, row_map) {
                            updated_parts.push(format!("{sheet_prefix}!{shifted_range}"));
                        }
                        continue;
                    }
                }
                updated_parts.push(trimmed.to_string());
            }
            if updated_parts.is_empty() {
                None
            } else {
                Some(format!(
                    "{open_tag}{}{close_tag}",
                    xml_escape_text(&updated_parts.join(","))
                ))
            }
        } else {
            let local_sheet = local_sheet_id.and_then(|idx| sheets.get(idx));
            let local_map = local_sheet
                .and_then(|(_, p)| p.as_ref())
                .and_then(|p| sheet_row_maps_by_path.get(p))
                .copied()
                .unwrap_or(&empty_map);
            let local_name_lower = local_sheet.map(|(n, _)| n.to_lowercase());
            let rewritten = rewrite_formula_refs(
                &unescaped_body,
                local_map,
                local_name_lower.as_deref(),
                Some(sheet_row_maps_by_name),
                None,
            );
            Some(format!(
                "{open_tag}{}{close_tag}",
                xml_escape_text(&rewritten)
            ))
        }
    })
}

fn range_row_span(range: &str) -> Option<u32> {
    if let Some((lhs, rhs)) = range.split_once(':') {
        let (_, r1) = split_cell_ref(lhs)?;
        let (_, r2) = split_cell_ref(rhs)?;
        let (lo, hi) = if r1 <= r2 { (r1, r2) } else { (r2, r1) };
        Some(hi.saturating_sub(lo).saturating_add(1))
    } else {
        split_cell_ref(range).map(|_| 1)
    }
}

pub(super) fn rewrite_table_xml(xml: &str, row_map: &RowTransformMap) -> Option<String> {
    if !row_map.has_shifts() {
        return Some(xml.to_string());
    }
    let prefix = detect_xml_prefix(xml, "table")
        .map(|(p, _)| p)
        .unwrap_or("");
    let table_tag = qname(prefix, "table");
    let Some(start) = find_next_tag(xml, 0, &table_tag) else {
        return Some(xml.to_string());
    };
    let Some(open_end) = find_tag_end(xml, start) else {
        return Some(xml.to_string());
    };
    let open_tag = &xml[start..=open_end];
    let header_rows = extract_attr(open_tag, "headerRowCount")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(1);
    let totals_rows = extract_attr(open_tag, "totalsRowCount")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    let min_non_data_rows = header_rows.saturating_add(totals_rows);
    let updated_root = if let Some(raw_ref) = extract_attr(open_tag, "ref") {
        let shifted = shift_space_separated_ranges(raw_ref, row_map)?;
        if let Some(span) = range_row_span(&shifted) {
            if span <= min_non_data_rows {
                return None;
            }
        }
        let mut out = String::with_capacity(xml.len() + 16);
        out.push_str(&xml[..start]);
        out.push_str(&replace_attr_value(open_tag, "ref", &shifted));
        out.push_str(&xml[open_end + 1..]);
        out
    } else {
        xml.to_string()
    };
    Some(rewrite_auto_filter(&updated_root, row_map, prefix))
}

pub(super) fn strip_table_part_from_sheet(sheet_xml: &str, rel_id: &str) -> String {
    let prefix = detect_xml_prefix(sheet_xml, "worksheet")
        .map(|(p, _)| p)
        .unwrap_or("");
    let tps_tag = qname(prefix, "tableParts");
    let tp_tag = qname(prefix, "tablePart");
    rewrite_container_children(
        sheet_xml,
        &tps_tag,
        &tp_tag,
        |elem, kept| {
            let Some(el_end) = find_tag_end(elem, 0) else {
                return;
            };
            let el_open = &elem[..=el_end];
            let id = extract_attr(el_open, "r:id").or_else(|| extract_attr(el_open, "id"));
            if id != Some(rel_id) {
                kept.push(elem.to_string());
            }
        },
        |open_tag, kept| {
            if find_attr_span(open_tag, "count").is_some() {
                replace_attr_value(open_tag, "count", &kept.len().to_string())
            } else {
                open_tag.to_string()
            }
        },
    )
}

fn strip_vml_deleted_shapes(xml: &str, row_map: &RowTransformMap) -> String {
    if row_map.deleted.is_empty() {
        return xml.to_string();
    }
    let mut updated = xml.to_string();
    for shape_tag in ["v:shape", "shape"] {
        let close_tag = format!("</{shape_tag}>");
        updated = rewrite_tag_elements(&updated, shape_tag, |open_tag, body_opt| {
            let Some(body) = body_opt else {
                return Some(open_tag.to_string());
            };
            for row_tag in ["x:Row", "Row"] {
                if let Some(r_start) = find_next_tag(body, 0, row_tag) {
                    if let Some(r_open_end) = find_tag_end(body, r_start) {
                        let r_close = format!("</{row_tag}>");
                        if let Some(r_close_pos) = find_close_tag(body, r_open_end + 1, &r_close) {
                            if let Ok(r0) = body[r_open_end + 1..r_close_pos].trim().parse::<u32>()
                            {
                                if row_map.deleted.contains(&r0.saturating_add(1)) {
                                    return None;
                                }
                            }
                            break;
                        }
                    }
                }
            }
            Some(format!("{open_tag}{body}{close_tag}"))
        });
    }
    updated
}

pub(super) fn rewrite_comments_xml(
    xml: &str,
    row_map: &RowTransformMap,
    local_tag: &str,
) -> String {
    if !row_map.has_shifts() {
        return xml.to_string();
    }
    let prefix = detect_xml_prefix(xml, local_tag)
        .map(|(p, _)| p)
        .unwrap_or("");
    let tag = qname(prefix, local_tag);
    let close_tag = format!("</{tag}>");
    rewrite_tag_elements(xml, &tag, |open_tag, body_opt| {
        let Some(raw_ref) = extract_attr(open_tag, "ref") else {
            return Some(match body_opt {
                Some(body) => format!("{open_tag}{body}{close_tag}"),
                None => open_tag.to_string(),
            });
        };
        let new_ref = if let Some((col, row)) = split_cell_ref(raw_ref.trim()) {
            if row_map.deleted.contains(&row) {
                return None;
            }
            let new_row = row_map.map_start(row)?;
            format!("{col}{new_row}")
        } else {
            shift_space_separated_ranges(raw_ref, row_map)?
        };
        let new_open = replace_attr_value(open_tag, "ref", &new_ref);
        Some(match body_opt {
            Some(body) => format!("{new_open}{body}{close_tag}"),
            None => new_open,
        })
    })
}

pub(super) fn rewrite_vml_drawing(xml: &str, row_map: &RowTransformMap) -> String {
    if !row_map.has_shifts() {
        return xml.to_string();
    }
    let mut updated = strip_vml_deleted_shapes(xml, row_map);
    for tag in ["x:Row", "Row"] {
        updated = rewrite_tag_body(&updated, tag, |body| {
            let r0 = body.trim().parse::<u32>().ok()?;
            let new_r1 = row_map.map_start(r0.saturating_add(1))?;
            Some(new_r1.saturating_sub(1).to_string())
        });
    }
    for tag in ["x:Anchor", "Anchor"] {
        updated = rewrite_tag_body(&updated, tag, |body| {
            let mut parts: Vec<String> = body.split(',').map(|s| s.trim().to_string()).collect();
            if parts.len() != 8 {
                return None;
            }
            if let Ok(r0) = parts[2].parse::<u32>() {
                if let Some(new_r1) = row_map.map_start(r0.saturating_add(1)) {
                    parts[2] = new_r1.saturating_sub(1).to_string();
                }
            }
            if let Ok(r0) = parts[6].parse::<u32>() {
                if let Some(new_r1) = row_map.map_end(r0.saturating_add(1)) {
                    parts[6] = new_r1.saturating_sub(1).to_string();
                }
            }
            Some(parts.join(", "))
        });
    }
    updated
}

pub(super) fn rewrite_drawing_xml(xml: &str, row_map: &RowTransformMap) -> String {
    if !row_map.has_shifts() {
        return xml.to_string();
    }
    let prefix = detect_xml_prefix(xml, "from")
        .or_else(|| detect_xml_prefix(xml, "to"))
        .map(|(p, _)| p)
        .unwrap_or("");
    let row_tag = qname(prefix, "row");
    let from_tag = qname(prefix, "from");
    let to_tag = qname(prefix, "to");

    let rewrite_anchor = |input: &str, block_tag: &str, use_end: bool| -> String {
        rewrite_tag_body(input, block_tag, |inner| {
            Some(rewrite_tag_body(inner, &row_tag, |body| {
                let r0 = body.trim().parse::<u32>().ok()?;
                let mapped = if use_end {
                    row_map.map_end(r0.saturating_add(1))
                } else {
                    row_map.map_start(r0.saturating_add(1))
                };
                mapped.map(|new_r1| new_r1.saturating_sub(1).to_string())
            }))
        })
    };

    let updated = rewrite_anchor(xml, &from_tag, false);
    rewrite_anchor(&updated, &to_tag, true)
}

pub(super) fn rewrite_chart_xml(
    xml: &str,
    all_sheet_maps: &HashMap<String, &RowTransformMap>,
) -> String {
    if !all_sheet_maps.values().any(|rm| rm.has_shifts()) {
        return xml.to_string();
    }
    let Some((prefix, _)) = detect_xml_prefix(xml, "f") else {
        return xml.to_string();
    };
    let f_tag = qname(prefix, "f");
    let empty_map = RowTransformMap::new();
    rewrite_inner_formula_tags(xml, &f_tag, &empty_map, None, all_sheet_maps)
}
