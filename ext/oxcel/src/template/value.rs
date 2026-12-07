use std::collections::HashMap;

use magnus::{prelude::*, Error, Float, Integer, Ruby, Value};
use quick_xml::events::Event;
use quick_xml::Reader as XmlReader;

use super::xml::{
    extract_attr, extract_tag_inner, find_tag_end, has_child_tag, qname, strip_invalid_xml_chars,
    unwrap_cdata, xml_escape, xml_escape_text, xml_unescape,
};

#[derive(Clone, Debug)]
pub(crate) enum TemplateVal {
    Empty,
    Str(String),
    Int(i64),
    Num(f64),
    Bool(bool),
}

impl TemplateVal {
    pub(super) fn to_display_string(&self) -> String {
        match self {
            TemplateVal::Empty => String::new(),
            TemplateVal::Str(s) => s.clone(),
            TemplateVal::Int(i) => i.to_string(),
            TemplateVal::Num(n) => {
                if n.is_finite()
                    && n.fract() == 0.0
                    && *n >= (i64::MIN as f64)
                    && *n < (i64::MAX as f64)
                {
                    #[allow(
                        clippy::cast_possible_truncation,
                        reason = "Value is verified finite, integral, and strictly within i64 bounds"
                    )]
                    let int_val = *n as i64;
                    int_val.to_string()
                } else {
                    n.to_string()
                }
            }
            TemplateVal::Bool(b) => {
                if *b {
                    "TRUE".to_string()
                } else {
                    "FALSE".to_string()
                }
            }
        }
    }
}

const EMPTY_VAL: TemplateVal = TemplateVal::Empty;

fn normalize_template_float(num: f64) -> TemplateVal {
    if !num.is_finite() {
        TemplateVal::Empty
    } else if num == 0.0 {
        TemplateVal::Num(0.0)
    } else {
        TemplateVal::Num(num)
    }
}

pub(super) fn value_to_template_val(ruby: &Ruby, val: Value) -> Result<TemplateVal, Error> {
    if val.is_nil() {
        return Ok(TemplateVal::Empty);
    }
    if val.is_kind_of(ruby.class_true_class()) {
        return Ok(TemplateVal::Bool(true));
    }
    if val.is_kind_of(ruby.class_false_class()) {
        return Ok(TemplateVal::Bool(false));
    }
    if let Some(int_val) = Integer::from_value(val) {
        if let Ok(i) = int_val.to_i64() {
            return Ok(TemplateVal::Int(i));
        }
        let bits: usize = val.funcall("bit_length", ())?;
        if bits <= 1023 {
            let num: f64 = val.funcall("to_f", ())?;
            if num.is_finite() {
                return Ok(normalize_template_float(num));
            }
        }
        let s: String = val.funcall("to_s", ())?;
        return Ok(TemplateVal::Str(s));
    }
    if let Some(flt_val) = Float::from_value(val) {
        return Ok(normalize_template_float(flt_val.to_f64()));
    }
    if val.is_kind_of(ruby.class_numeric()) {
        if let Ok(num) = val.funcall::<_, _, f64>("to_f", ()) {
            return Ok(normalize_template_float(num));
        }
    }
    let s: String = val.funcall("to_s", ())?;
    Ok(TemplateVal::Str(s))
}

fn truncate_utf16(input: &str, max_units: usize) -> String {
    let mut used = 0usize;
    let mut end_byte = input.len();
    for (byte_idx, ch) in input.char_indices() {
        let w = ch.len_utf16();
        if used + w > max_units {
            end_byte = byte_idx;
            break;
        }
        used += w;
    }
    input[..end_byte].to_string()
}

fn sanitize_formula_str(s: &str, escape_formulas: bool) -> String {
    if escape_formulas
        && matches!(
            s.as_bytes().first(),
            Some(b'=' | b'+' | b'-' | b'@' | b'\t' | b'\r' | b'\n')
        )
    {
        format!("'{s}")
    } else {
        s.to_string()
    }
}

pub(super) fn parse_shared_strings(xml: &str) -> Vec<String> {
    let mut reader = XmlReader::from_str(xml);
    let mut strings = Vec::new();
    let mut in_si = false;
    let mut in_rph = false;
    let mut in_t = false;
    let mut current = String::new();
    let mut buf = Vec::new();

    loop {
        buf.clear();
        match reader.read_event_into(&mut buf) {
            Ok(Event::Empty(e)) => {
                if e.local_name().as_ref() == "si" {
                    strings.push(String::new());
                }
            }
            Ok(Event::Start(e)) => match e.local_name().as_ref() {
                "si" => {
                    in_si = true;
                    in_rph = false;
                    current.clear();
                }
                "rPh" if in_si => {
                    in_rph = true;
                }
                "t" if in_si && !in_rph => {
                    in_t = true;
                }
                _ => {}
            },
            Ok(Event::End(e)) => match e.local_name().as_ref() {
                "si" => {
                    strings.push(std::mem::take(&mut current));
                    in_si = false;
                    in_rph = false;
                    in_t = false;
                }
                "rPh" => {
                    in_rph = false;
                }
                "t" => {
                    in_t = false;
                }
                _ => {}
            },
            Ok(Event::Text(e)) if in_si && in_t && !in_rph => {
                current.push_str(&xml_unescape(e.as_ref()));
            }
            Ok(Event::GeneralRef(e)) if in_si && in_t && !in_rph => {
                current.push_str(&xml_unescape(&format!("&{};", e.as_ref())));
            }
            Ok(Event::CData(e)) if in_si && in_t && !in_rph => {
                current.push_str(e.as_ref());
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    strings
}

fn extract_inline_str_text(cell_xml: &str) -> String {
    let mut reader = XmlReader::from_str(cell_xml);
    let mut combined = String::new();
    let mut in_rph = false;
    let mut in_t = false;
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => match e.local_name().as_ref() {
                "rPh" => in_rph = true,
                "t" if !in_rph => in_t = true,
                _ => {}
            },
            Ok(Event::End(e)) => match e.local_name().as_ref() {
                "rPh" => in_rph = false,
                "t" => in_t = false,
                _ => {}
            },
            Ok(Event::Text(e)) if in_t && !in_rph => {
                combined.push_str(&xml_unescape(e.as_ref()));
            }
            Ok(Event::GeneralRef(e)) if in_t && !in_rph => {
                combined.push_str(&xml_unescape(&format!("&{};", e.as_ref())));
            }
            Ok(Event::CData(e)) if in_t && !in_rph => {
                combined.push_str(e.as_ref());
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    combined
}

pub(super) fn extract_cell_text(
    cell_xml: &str,
    shared_strings: &[String],
    prefix: &str,
) -> Option<String> {
    let open_end = find_tag_end(cell_xml, 0)?;
    let open_tag = &cell_xml[..=open_end];
    let cell_type = extract_attr(open_tag, "t");
    let v_open = format!("<{}", qname(prefix, "v"));
    let v_close = format!("</{}>", qname(prefix, "v"));
    match cell_type {
        Some("s") => {
            let inner = extract_tag_inner(cell_xml, &v_open, &v_close)?;
            let idx = inner.trim().parse::<usize>().ok()?;
            shared_strings.get(idx).cloned()
        }
        Some("inlineStr") => Some(extract_inline_str_text(cell_xml)),
        Some("str") => {
            let inner = extract_tag_inner(cell_xml, &v_open, &v_close)?;
            Some(unwrap_cdata(inner))
        }
        _ => None,
    }
}

pub(super) fn find_placeholder_spans(text: &str) -> Vec<(usize, usize, &str)> {
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut i = 0;
    let mut open_start: Option<usize> = None;
    while i + 1 < bytes.len() {
        if bytes[i] == b'{' && bytes[i + 1] == b'{' {
            while i + 2 < bytes.len() && bytes[i + 2] == b'{' {
                i += 1;
            }
            open_start = Some(i);
            i += 2;
        } else if bytes[i] == b'}' && bytes[i + 1] == b'}' {
            if let Some(start) = open_start.take() {
                let key = text[start + 2..i].trim();
                spans.push((start, i + 2, key));
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    spans
}

pub(super) fn extract_placeholders(text: &str) -> Vec<&str> {
    find_placeholder_spans(text)
        .into_iter()
        .filter_map(|(_, _, key)| if key.is_empty() { None } else { Some(key) })
        .collect()
}

pub(super) fn render_cell_with_value(
    col: &str,
    new_row: u32,
    style_attr: Option<&str>,
    val: &TemplateVal,
    escape_formulas: bool,
    prefix: &str,
) -> String {
    let s_part = match style_attr {
        Some(s) if s.bytes().all(|b| b.is_ascii_digit()) => format!(" s=\"{s}\""),
        Some(s) => format!(" s=\"{}\"", xml_escape_text(s)),
        None => String::new(),
    };
    let c_tag = qname(prefix, "c");
    let v_tag = qname(prefix, "v");
    let is_tag = qname(prefix, "is");
    let t_tag = qname(prefix, "t");
    match val {
        TemplateVal::Empty => format!("<{c_tag} r=\"{col}{new_row}\"{s_part}/>"),
        TemplateVal::Int(i) => {
            format!("<{c_tag} r=\"{col}{new_row}\"{s_part}><{v_tag}>{i}</{v_tag}></{c_tag}>")
        }
        TemplateVal::Num(n) => {
            format!("<{c_tag} r=\"{col}{new_row}\"{s_part}><{v_tag}>{n}</{v_tag}></{c_tag}>")
        }
        TemplateVal::Bool(b) => {
            let flag = if *b { "1" } else { "0" };
            format!(
                "<{c_tag} r=\"{col}{new_row}\"{s_part} t=\"b\"><{v_tag}>{flag}</{v_tag}></{c_tag}>"
            )
        }
        TemplateVal::Str(text) => {
            let cleaned = strip_invalid_xml_chars(text);
            let safe_full = sanitize_formula_str(&cleaned, escape_formulas);
            let safe = truncate_utf16(&safe_full, 32_767);
            let escaped = xml_escape(&safe);
            let space_attr = if safe.starts_with([' ', '\t', '\r', '\n'])
                || safe.ends_with([' ', '\t', '\r', '\n'])
                || safe.contains(['\n', '\r'])
            {
                " xml:space=\"preserve\""
            } else {
                ""
            };
            format!(
                "<{c_tag} r=\"{col}{new_row}\"{s_part} t=\"inlineStr\"><{is_tag}><{t_tag}{space_attr}>{escaped}</{t_tag}></{is_tag}></{c_tag}>"
            )
        }
    }
}

pub(super) fn resolve_key<'a>(
    key: &str,
    scalars: &'a HashMap<String, TemplateVal>,
    row_scope: Option<(&str, &'a HashMap<String, TemplateVal>)>,
) -> Option<&'a TemplateVal> {
    if let Some((table_name, row_map)) = row_scope {
        let prefix = format!("{table_name}.");
        if let Some(col_key) = key.strip_prefix(&prefix) {
            return Some(row_map.get(col_key).unwrap_or(&EMPTY_VAL));
        }
    }
    if let Some(v) = scalars.get(key) {
        return Some(v);
    }
    if let Some((_, row_map)) = row_scope {
        if let Some(v) = row_map.get(key) {
            return Some(v);
        }
    }
    None
}

pub(super) fn render_interpolated_text(
    text: &str,
    scalars: &HashMap<String, TemplateVal>,
    row_scope: Option<(&str, &HashMap<String, TemplateVal>)>,
) -> Option<String> {
    let spans = find_placeholder_spans(text);
    if spans.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    let mut changed = false;
    for (start, end, key) in spans {
        if !key.is_empty() {
            if let Some(resolved) = resolve_key(key, scalars, row_scope) {
                out.push_str(&text[cursor..start]);
                out.push_str(&resolved.to_display_string());
                cursor = end;
                changed = true;
            }
        }
    }
    if !changed {
        return None;
    }
    out.push_str(&text[cursor..]);
    Some(out)
}

pub(super) fn detect_table_for_row<'a>(
    cells: &[&str],
    shared_strings: &[String],
    tables: &'a HashMap<String, Vec<HashMap<String, TemplateVal>>>,
    prefix: &str,
) -> Option<&'a str> {
    let f_tag = qname(prefix, "f");
    for cell in cells {
        if let Some(open_end) = find_tag_end(cell, 0) {
            if has_child_tag(&cell[open_end + 1..], &f_tag) {
                continue;
            }
        }
        let Some(text) = extract_cell_text(cell, shared_strings, prefix) else {
            continue;
        };
        for key in extract_placeholders(&text) {
            let mut end = key.len();
            while let Some(dot) = key[..end].rfind('.') {
                let candidate = &key[..dot];
                if let Some((table_key, _)) = tables.get_key_value(candidate) {
                    return Some(table_key.as_str());
                }
                end = dot;
            }
        }
    }
    None
}
