use std::collections::HashMap;

use super::formula::{
    col_index_to_letters, col_letters_to_index, extract_shared_formula_master,
    materialize_shared_follower, rewrite_formula_refs, rewrite_formula_tag_body,
    shift_row_num_checked, split_cell_ref, strip_formula_cached_value, FormulaCellCtx,
    RowTransformMap,
};
use super::ooxml_parts::{
    rewrite_auto_filter, rewrite_conditional_formattings, rewrite_data_validations,
    rewrite_dimension, rewrite_hyperlinks, rewrite_merge_cells, rewrite_row_breaks,
    rewrite_x14_extensions,
};
use super::value::{
    detect_table_for_row, extract_cell_text, extract_placeholders, render_cell_with_value,
    render_interpolated_text, resolve_key, TemplateVal,
};
use super::xml::{
    detect_xml_prefix, extract_attr, find_close_tag, find_tag_end, has_child_tag, qname,
    remove_attr, split_elements, upsert_attr,
};

struct PlannedRow<'a> {
    row_xml: &'a str,
    open_tag: &'a str,
    orig_row: u32,
    is_self_closing: bool,
    cells: Vec<&'a str>,
    table_name: Option<&'a str>,
    first_new: u32,
}

pub(super) struct PlannedSheet<'a> {
    prefix: &'a str,
    head: &'a str,
    sd_open_tag: &'a str,
    sd_close_tag: String,
    body_len: usize,
    tail: &'a str,
    row_close_tag: String,
    rows: Vec<PlannedRow<'a>>,
    pub(super) row_map: RowTransformMap,
    max_out_row: u32,
    has_table_rows: bool,
    shared_masters: HashMap<String, (u32, usize, String)>,
}

struct CellRenderCtx<'a> {
    shared_strings: &'a [String],
    scalars: &'a HashMap<String, TemplateVal>,
    row_map: &'a RowTransformMap,
    has_table_rows: bool,
    current_sheet_lower: Option<&'a str>,
    all_sheet_maps: &'a HashMap<String, &'a RowTransformMap>,
    shared_masters: &'a HashMap<String, (u32, usize, String)>,
    string_policy: crate::value::ExcelStringPolicy,
    prefix: &'a str,
    warnings: &'a mut Vec<String>,
}

fn render_cell_xml(
    cell_xml: &str,
    orig_row: u32,
    first_new: u32,
    new_row: u32,
    next_col_idx: &mut usize,
    row_scope: Option<(&str, &HashMap<String, TemplateVal>)>,
    ctx: &mut CellRenderCtx<'_>,
) -> Result<String, crate::error::TemplateError> {
    let Some(open_end) = find_tag_end(cell_xml, 0) else {
        return Ok(cell_xml.to_string());
    };
    let open_tag = &cell_xml[..=open_end];
    let col_owned: String;
    let cur_col_idx: usize;
    let col: &str =
        if let Some((parsed_col, _)) = extract_attr(open_tag, "r").and_then(split_cell_ref) {
            cur_col_idx = col_letters_to_index(parsed_col);
            *next_col_idx = cur_col_idx + 1;
            parsed_col
        } else {
            cur_col_idx = *next_col_idx;
            col_owned = col_index_to_letters(cur_col_idx);
            *next_col_idx += 1;
            &col_owned
        };
    let style_attr = extract_attr(open_tag, "s");
    let rest = &cell_xml[open_end + 1..];
    let f_tag = qname(ctx.prefix, "f");
    let has_formula = has_child_tag(rest, &f_tag);

    if !has_formula {
        if let Some(text) = extract_cell_text(cell_xml, ctx.shared_strings, ctx.prefix) {
            let placeholders = extract_placeholders(&text);
            if !placeholders.is_empty() {
                let trimmed = text.trim();
                if placeholders.len() == 1
                    && trimmed.starts_with("{{")
                    && !trimmed.starts_with("{{{")
                    && trimmed.ends_with("}}")
                    && trimmed[2..trimmed.len() - 2].trim() == placeholders[0]
                {
                    if let Some(resolved) = resolve_key(placeholders[0], ctx.scalars, row_scope) {
                        return render_cell_with_value(
                            col,
                            new_row,
                            style_attr,
                            resolved,
                            ctx.string_policy,
                            ctx.prefix,
                            ctx.warnings,
                        );
                    }
                }

                if let Some(replaced) = render_interpolated_text(&text, ctx.scalars, row_scope) {
                    let val = TemplateVal::Str(replaced);
                    return render_cell_with_value(
                        col,
                        new_row,
                        style_attr,
                        &val,
                        ctx.string_policy,
                        ctx.prefix,
                        ctx.warnings,
                    );
                }
            }
        }
    }

    let new_ref = format!("{col}{new_row}");
    let mut updated_open = upsert_attr(open_tag, "r", &new_ref);
    let body = if has_formula {
        updated_open = remove_attr(&updated_open, "t");
        let stripped = strip_formula_cached_value(rest, ctx.prefix);
        let any_shifts = ctx.row_map.has_shifts()
            || ctx.has_table_rows
            || ctx.all_sheet_maps.values().any(|rm| rm.has_shifts());
        let is_repeating = row_scope.is_some();
        let materialized = if is_repeating || any_shifts {
            materialize_shared_follower(
                &stripped,
                ctx.prefix,
                orig_row,
                cur_col_idx,
                ctx.shared_masters,
            )
        } else {
            stripped
        };
        if is_repeating || any_shifts {
            let cell_ctx = FormulaCellCtx {
                cell_col: col,
                orig_row,
                new_row,
                is_repeating,
            };
            let repeating = is_repeating.then_some((orig_row, first_new, new_row));
            rewrite_formula_tag_body(
                &materialized,
                ctx.prefix,
                true,
                ctx.row_map,
                &cell_ctx,
                |f| {
                    rewrite_formula_refs(
                        f,
                        ctx.row_map,
                        ctx.current_sheet_lower,
                        Some(ctx.all_sheet_maps),
                        repeating,
                    )
                },
            )
        } else {
            materialized
        }
    } else {
        rest.to_string()
    };
    let mut out = String::with_capacity(updated_open.len() + body.len());
    out.push_str(&updated_open);
    out.push_str(&body);
    Ok(out)
}

pub(super) fn plan_worksheet<'a>(
    xml: &'a str,
    shared_strings: &[String],
    tables: &'a HashMap<String, Vec<HashMap<String, TemplateVal>>>,
) -> Result<Option<PlannedSheet<'a>>, String> {
    let Some((prefix, sd_open_start)) = detect_xml_prefix(xml, "sheetData") else {
        return Ok(None);
    };
    let Some(sd_open_end) = find_tag_end(xml, sd_open_start) else {
        return Ok(None);
    };
    let sd_open_tag = &xml[sd_open_start..=sd_open_end];
    if sd_open_tag.ends_with("/>") {
        return Ok(None);
    }
    let sd_body_start = sd_open_end + 1;
    let sd_close_tag = format!("</{}>", qname(prefix, "sheetData"));
    let Some(sd_body_end) = find_close_tag(xml, sd_body_start, &sd_close_tag) else {
        return Ok(None);
    };

    let head = &xml[..sd_open_start];
    let body = &xml[sd_body_start..sd_body_end];
    let tail = &xml[sd_body_end + sd_close_tag.len()..];

    let row_tag = qname(prefix, "row");
    let row_close_tag = format!("</{row_tag}>");
    let cell_tag = qname(prefix, "c");

    let raw_rows = split_elements(body, &row_tag);
    let mut row_map = RowTransformMap::new();
    let mut row_delta: i64 = 0;
    let mut max_out_row: u32 = 0;
    let mut fallback_row_num: u32 = 0;
    let mut has_table_rows = false;
    let mut rows: Vec<PlannedRow<'a>> = Vec::with_capacity(raw_rows.len());
    let mut shared_masters: HashMap<String, (u32, usize, String)> = HashMap::new();

    for row_xml in raw_rows {
        let Some(open_end) = find_tag_end(row_xml, 0) else {
            rows.push(PlannedRow {
                row_xml,
                open_tag: "",
                orig_row: 0,
                is_self_closing: false,
                cells: Vec::new(),
                table_name: None,
                first_new: 0,
            });
            continue;
        };
        let open_tag = &row_xml[..=open_end];
        let orig_row = extract_attr(open_tag, "r")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or_else(|| {
                fallback_row_num += 1;
                fallback_row_num
            });
        fallback_row_num = orig_row;

        let is_self_closing = open_tag.ends_with("/>");
        if is_self_closing {
            let shifted = shift_row_num_checked(orig_row, row_delta)?;
            row_map.record_mapped(orig_row, shifted, shifted, row_delta);
            max_out_row = max_out_row.max(shifted);
            rows.push(PlannedRow {
                row_xml,
                open_tag,
                orig_row,
                is_self_closing: true,
                cells: Vec::new(),
                table_name: None,
                first_new: shifted,
            });
            continue;
        }

        let inner_end =
            find_close_tag(row_xml, open_end + 1, &row_close_tag).unwrap_or(row_xml.len());
        let inner = &row_xml[open_end + 1..inner_end];
        let cells = split_elements(inner, &cell_tag);
        let mut scan_col_idx = 0usize;
        for &c_xml in &cells {
            let cur_c = if let Some(end_gt) = find_tag_end(c_xml, 0) {
                if let Some((col_str, _)) =
                    extract_attr(&c_xml[..=end_gt], "r").and_then(split_cell_ref)
                {
                    let idx = col_letters_to_index(col_str);
                    scan_col_idx = idx + 1;
                    idx
                } else {
                    let idx = scan_col_idx;
                    scan_col_idx += 1;
                    idx
                }
            } else {
                let idx = scan_col_idx;
                scan_col_idx += 1;
                idx
            };
            if let Some((si, expr)) = extract_shared_formula_master(c_xml, prefix) {
                shared_masters.insert(si, (orig_row, cur_c, expr));
            }
        }
        let table_name = detect_table_for_row(&cells, shared_strings, tables, prefix);

        if let Some(tname) = table_name {
            has_table_rows = true;
            let items = tables.get(tname).map(Vec::as_slice).unwrap_or(&[]);
            let first_new = shift_row_num_checked(orig_row, row_delta)?;
            if items.is_empty() {
                row_delta -= 1;
                row_map.record_deleted(orig_row, row_delta);
            } else {
                let last_offset = u32::try_from(items.len().saturating_sub(1)).map_err(|_| {
                    "Template expansion exceeds Excel limit of 1,048,576 rows".to_string()
                })?;
                let last_new = first_new.checked_add(last_offset).ok_or_else(|| {
                    "Template expansion exceeds Excel limit of 1,048,576 rows".to_string()
                })?;
                if last_new > 1_048_576 {
                    return Err(
                        "Template expansion exceeds Excel limit of 1,048,576 rows".to_string()
                    );
                }
                max_out_row = max_out_row.max(last_new);
                let extra = i64::try_from(items.len()).map_err(|_| {
                    "Template expansion exceeds Excel limit of 1,048,576 rows".to_string()
                })? - 1;
                row_delta += extra;
                row_map.record_mapped(orig_row, first_new, last_new, row_delta);
            }
            rows.push(PlannedRow {
                row_xml,
                open_tag,
                orig_row,
                is_self_closing: false,
                cells,
                table_name: Some(tname),
                first_new,
            });
        } else {
            let cur_row = shift_row_num_checked(orig_row, row_delta)?;
            row_map.record_mapped(orig_row, cur_row, cur_row, row_delta);
            max_out_row = max_out_row.max(cur_row);
            rows.push(PlannedRow {
                row_xml,
                open_tag,
                orig_row,
                is_self_closing: false,
                cells,
                table_name: None,
                first_new: cur_row,
            });
        }
    }

    Ok(Some(PlannedSheet {
        prefix,
        head,
        sd_open_tag,
        sd_close_tag,
        body_len: body.len(),
        tail,
        row_close_tag,
        rows,
        row_map,
        max_out_row,
        has_table_rows,
        shared_masters,
    }))
}

#[allow(
    clippy::too_many_arguments,
    reason = "Internal worksheet renderer threads borrowed plan, data maps, policy, and warning collector"
)]
pub(super) fn render_planned_worksheet(
    sheet: &PlannedSheet<'_>,
    shared_strings: &[String],
    scalars: &HashMap<String, TemplateVal>,
    tables: &HashMap<String, Vec<HashMap<String, TemplateVal>>>,
    current_sheet_lower: Option<&str>,
    all_sheet_maps: &HashMap<String, &RowTransformMap>,
    string_policy: crate::value::ExcelStringPolicy,
    warnings: &mut Vec<String>,
) -> Result<String, crate::error::TemplateError> {
    let mut ctx = CellRenderCtx {
        shared_strings,
        scalars,
        row_map: &sheet.row_map,
        has_table_rows: sheet.has_table_rows,
        current_sheet_lower,
        all_sheet_maps,
        shared_masters: &sheet.shared_masters,
        string_policy,
        prefix: sheet.prefix,
        warnings,
    };

    let mut emit_row = |out: &mut String,
                        plan: &PlannedRow<'_>,
                        cur_row: u32,
                        row_scope: Option<(&str, &HashMap<String, TemplateVal>)>|
     -> Result<(), crate::error::TemplateError> {
        let mut next_col_idx = 0usize;
        out.push_str(&upsert_attr(plan.open_tag, "r", &cur_row.to_string()));
        for cell in &plan.cells {
            out.push_str(&render_cell_xml(
                cell,
                plan.orig_row,
                plan.first_new,
                cur_row,
                &mut next_col_idx,
                row_scope,
                &mut ctx,
            )?);
        }
        out.push_str(&sheet.row_close_tag);
        Ok(())
    };

    let mut new_body = String::with_capacity(sheet.body_len + 256);
    for plan in &sheet.rows {
        if plan.open_tag.is_empty() {
            new_body.push_str(plan.row_xml);
            continue;
        }
        if plan.is_self_closing {
            new_body.push_str(&upsert_attr(
                plan.open_tag,
                "r",
                &plan.first_new.to_string(),
            ));
            continue;
        }
        if let Some(table_name) = plan.table_name {
            let items = tables.get(table_name).map(Vec::as_slice).unwrap_or(&[]);
            for (idx, item_map) in items.iter().enumerate() {
                let offset = u32::try_from(idx).unwrap_or(0);
                let cur_row = plan.first_new.saturating_add(offset);
                emit_row(&mut new_body, plan, cur_row, Some((table_name, item_map)))?;
            }
        } else {
            emit_row(&mut new_body, plan, plan.first_new, None)?;
        }
    }

    let new_head = rewrite_dimension(
        sheet.head,
        sheet.max_out_row,
        sheet.row_map.has_shifts(),
        sheet.prefix,
    );
    let mut new_tail = rewrite_merge_cells(sheet.tail, &sheet.row_map, sheet.prefix);
    new_tail = rewrite_auto_filter(&new_tail, &sheet.row_map, sheet.prefix);
    new_tail = rewrite_conditional_formattings(
        &new_tail,
        &sheet.row_map,
        current_sheet_lower,
        all_sheet_maps,
        sheet.prefix,
    );
    new_tail = rewrite_data_validations(
        &new_tail,
        &sheet.row_map,
        current_sheet_lower,
        all_sheet_maps,
        sheet.prefix,
    );
    new_tail = rewrite_hyperlinks(
        &new_tail,
        &sheet.row_map,
        current_sheet_lower,
        all_sheet_maps,
        sheet.prefix,
    );
    new_tail = rewrite_row_breaks(&new_tail, &sheet.row_map, sheet.prefix);
    new_tail = rewrite_x14_extensions(
        &new_tail,
        &sheet.row_map,
        current_sheet_lower,
        all_sheet_maps,
    );

    let mut out = String::with_capacity(new_head.len() + new_body.len() + new_tail.len() + 32);
    out.push_str(&new_head);
    out.push_str(sheet.sd_open_tag);
    out.push_str(&new_body);
    out.push_str(&sheet.sd_close_tag);
    out.push_str(&new_tail);
    Ok(out)
}
