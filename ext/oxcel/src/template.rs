use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read, Write};

use magnus::{
    prelude::*, r_hash::ForEach, Error, Float, Integer, RArray, RHash, RString, Ruby, Value,
};
use quick_xml::events::Event;
use quick_xml::Reader as XmlReader;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::error::{file_err, oxcel_err};
use crate::gvl::without_gvl;

const MAX_ZIP_ENTRY_BYTES: u64 = 256 * 1024 * 1024;
const MAX_ZIP_TOTAL_BYTES: u64 = 512 * 1024 * 1024;

fn normalize_zip_path(raw: &str) -> String {
    let unified = raw.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for seg in unified.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/").to_ascii_lowercase()
}

fn resolve_rel_target(base_dir: &str, target: &str) -> String {
    let unified = target.replace('\\', "/");
    if let Some(abs) = unified.strip_prefix('/') {
        normalize_zip_path(abs)
    } else if unified.to_ascii_lowercase().starts_with("xl/") || base_dir.is_empty() {
        normalize_zip_path(&unified)
    } else {
        normalize_zip_path(&format!("{base_dir}/{unified}"))
    }
}

fn read_entry_bytes_limited<R: Read>(
    reader: R,
    name: &str,
    total_read: &mut u64,
) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    reader
        .take(MAX_ZIP_ENTRY_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("Failed reading {name}: {e}"))?;
    let len = buf.len() as u64;
    if len > MAX_ZIP_ENTRY_BYTES {
        return Err(format!(
            "Zip entry {name:?} exceeds safety decompression limit ({MAX_ZIP_ENTRY_BYTES} bytes)"
        ));
    }
    *total_read = total_read.saturating_add(len);
    if *total_read > MAX_ZIP_TOTAL_BYTES {
        return Err(format!(
            "Archive total decompressed size exceeds safety limit ({MAX_ZIP_TOTAL_BYTES} bytes)"
        ));
    }
    Ok(buf)
}

fn read_entry_string_limited<R: Read>(
    reader: R,
    name: &str,
    total_read: &mut u64,
) -> Result<String, String> {
    let bytes = read_entry_bytes_limited(reader, name, total_read)?;
    String::from_utf8(bytes).map_err(|e| format!("Invalid UTF-8 in {name}: {e}"))
}

fn detect_xml_prefix<'a>(xml: &'a str, local_name: &str) -> Option<(&'a str, usize)> {
    let bytes = xml.as_bytes();
    let mut pos = 0;
    while let Some(rel) = xml[pos..].find('<') {
        let lt = pos + rel;
        let rest = &xml[lt..];
        if rest.starts_with("<!--") {
            if let Some(end) = rest.find("-->") {
                pos = lt + end + 3;
                continue;
            }
            break;
        }
        if rest.starts_with("<![CDATA[") {
            if let Some(end) = rest.find("]]>") {
                pos = lt + end + 3;
                continue;
            }
            break;
        }
        if rest.starts_with("<?") {
            if let Some(end) = rest.find("?>") {
                pos = lt + end + 2;
                continue;
            }
            break;
        }
        if matches!(bytes.get(lt + 1), Some(b'/' | b'!')) {
            pos = lt + 2;
            continue;
        }
        let mut name_end = lt + 1;
        while name_end < bytes.len()
            && !matches!(bytes[name_end], b' ' | b'>' | b'/' | b'\t' | b'\n' | b'\r')
        {
            name_end += 1;
        }
        let qname_str = &xml[lt + 1..name_end];
        if qname_str == local_name {
            return Some(("", lt));
        }
        if let Some((prefix_no_colon, local)) = qname_str.split_once(':') {
            if !prefix_no_colon.is_empty() && local == local_name {
                return Some((&xml[lt + 1..lt + 1 + prefix_no_colon.len() + 1], lt));
            }
        }
        pos = name_end;
    }
    None
}

fn qname(prefix: &str, local: &str) -> String {
    if prefix.is_empty() {
        local.to_string()
    } else {
        format!("{prefix}{local}")
    }
}

#[derive(Clone, Debug)]
enum TemplateVal {
    Empty,
    Str(String),
    Int(i64),
    Num(f64),
    Bool(bool),
}

impl TemplateVal {
    fn to_display_string(&self) -> String {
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

fn normalize_template_float(num: f64) -> TemplateVal {
    if !num.is_finite() {
        TemplateVal::Empty
    } else if num == 0.0 {
        TemplateVal::Num(0.0)
    } else {
        TemplateVal::Num(num)
    }
}

fn value_to_template_val(ruby: &Ruby, val: Value) -> Result<TemplateVal, Error> {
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
        let num: f64 = val.funcall("to_f", ())?;
        return Ok(normalize_template_float(num));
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

fn is_valid_xml_char(ch: char) -> bool {
    let cp = ch as u32;
    matches!(cp, 0x09 | 0x0A | 0x0D | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF)
}

fn strip_invalid_xml_chars(input: &str) -> String {
    input.chars().filter(|&ch| is_valid_xml_char(ch)).collect()
}

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if !is_valid_xml_char(ch) {
            continue;
        }
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn xml_escape_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if !is_valid_xml_char(ch) {
            continue;
        }
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

fn decode_numeric_entity(entity: &str) -> Option<char> {
    let code = if let Some(hex) = entity
        .strip_prefix("#x")
        .or_else(|| entity.strip_prefix("#X"))
    {
        u32::from_str_radix(hex, 16).ok()?
    } else {
        let dec = entity.strip_prefix('#')?;
        dec.parse::<u32>().ok()?
    };
    char::from_u32(code)
}

fn xml_unescape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';') {
            let entity = &after[..semi];
            match entity {
                "lt" => {
                    out.push('<');
                    rest = &after[semi + 1..];
                    continue;
                }
                "gt" => {
                    out.push('>');
                    rest = &after[semi + 1..];
                    continue;
                }
                "quot" => {
                    out.push('"');
                    rest = &after[semi + 1..];
                    continue;
                }
                "apos" => {
                    out.push('\'');
                    rest = &after[semi + 1..];
                    continue;
                }
                "amp" => {
                    out.push('&');
                    rest = &after[semi + 1..];
                    continue;
                }
                _ => {
                    if let Some(ch) = decode_numeric_entity(entity) {
                        out.push(ch);
                        rest = &after[semi + 1..];
                        continue;
                    }
                }
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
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

fn parse_shared_strings(xml: &str) -> Vec<String> {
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

fn split_cell_ref(cell_ref: &str) -> Option<(&str, u32)> {
    let split_idx = cell_ref.find(|c: char| c.is_ascii_digit())?;
    let col = &cell_ref[..split_idx];
    let row = cell_ref[split_idx..].parse::<u32>().ok()?;
    if col.is_empty() {
        return None;
    }
    Some((col, row))
}

fn find_attr_span(tag: &str, attr_name: &str) -> Option<(usize, usize, usize)> {
    let bytes = tag.as_bytes();
    let mut i = 0;
    if bytes.first() == Some(&b'<') {
        i += 1;
        while i < bytes.len() && !matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'/') {
            i += 1;
        }
    }
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || matches!(bytes[i], b'>' | b'/') {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && !matches!(bytes[i], b'=' | b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'/')
        {
            i += 1;
        }
        let name_end = i;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if bytes.get(i) != Some(&b'=') {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let Some(&quote) = bytes.get(i) else {
            break;
        };
        if quote != b'"' && quote != b'\'' {
            break;
        }
        let val_start = i + 1;
        let end_rel = tag[val_start..].find(char::from(quote))?;
        let val_end = val_start + end_rel;
        if &tag[name_start..name_end] == attr_name {
            return Some((name_start, val_start, val_end));
        }
        i = val_end + 1;
    }
    None
}

fn extract_attr<'a>(tag: &'a str, attr_name: &str) -> Option<&'a str> {
    let (_, val_start, val_end) = find_attr_span(tag, attr_name)?;
    Some(&tag[val_start..val_end])
}

fn extract_prefixed_attr<'a>(tag: &'a str, local_name: &str) -> Option<&'a str> {
    let bytes = tag.as_bytes();
    let mut i = 0;
    if bytes.first() == Some(&b'<') {
        i += 1;
        while i < bytes.len() && !matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'/') {
            i += 1;
        }
    }
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || matches!(bytes[i], b'>' | b'/') {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && !matches!(bytes[i], b'=' | b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'/')
        {
            i += 1;
        }
        let name_end = i;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if bytes.get(i) != Some(&b'=') {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let Some(&quote) = bytes.get(i) else {
            break;
        };
        if quote != b'"' && quote != b'\'' {
            break;
        }
        let val_start = i + 1;
        let end_rel = tag[val_start..].find(char::from(quote))?;
        let val_end = val_start + end_rel;
        let full_name = &tag[name_start..name_end];
        if let Some((prefix, local)) = full_name.split_once(':') {
            if !prefix.is_empty() && local == local_name {
                return Some(&tag[val_start..val_end]);
            }
        }
        i = val_end + 1;
    }
    None
}

fn extract_tag_inner<'a>(xml: &'a str, open_tag: &str, close_tag: &str) -> Option<&'a str> {
    let bytes = xml.as_bytes();
    let mut search_from = 0;
    while let Some(rel) = xml[search_from..].find(open_tag) {
        let start = search_from + rel;
        let after_name = start + open_tag.len();
        if !matches!(
            bytes.get(after_name).copied(),
            Some(b'>' | b' ' | b'\t' | b'\n' | b'\r')
        ) {
            search_from = after_name;
            continue;
        }
        let open_end = xml[start..].find('>')? + start;
        if bytes.get(open_end.saturating_sub(1)) == Some(&b'/') {
            search_from = open_end + 1;
            continue;
        }
        let after_open = open_end + 1;
        let end = xml[after_open..].find(close_tag)? + after_open;
        return Some(&xml[after_open..end]);
    }
    None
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

fn extract_cell_text(cell_xml: &str, shared_strings: &[String], prefix: &str) -> Option<String> {
    let open_end = cell_xml.find('>')?;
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
            Some(xml_unescape(inner))
        }
        _ => None,
    }
}

fn extract_placeholders(text: &str) -> Vec<&str> {
    let mut keys = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            break;
        };
        if let Some(inner) = after[..end].find("{{") {
            rest = &after[inner..];
            continue;
        }
        let key = after[..end].trim();
        if !key.is_empty() {
            keys.push(key);
        }
        rest = &after[end + 2..];
    }
    keys
}

fn replace_attr_r(tag: &str, new_r: &str) -> String {
    if find_attr_span(tag, "r").is_some() {
        return replace_attr_value(tag, "r", new_r);
    }
    if let Some(prefix) = tag.strip_suffix("/>") {
        format!("{prefix} r=\"{new_r}\"/>")
    } else if let Some(prefix) = tag.strip_suffix('>') {
        format!("{prefix} r=\"{new_r}\">")
    } else {
        tag.to_string()
    }
}

fn split_elements<'a>(body: &'a str, tag_name: &str) -> Vec<&'a str> {
    let mut items = Vec::new();
    let open_prefix = format!("<{tag_name}");
    let close_tag = format!("</{tag_name}>");
    let mut pos = 0;

    while let Some(rel) = body[pos..].find(&open_prefix) {
        let start = pos + rel;
        let after_name = start + open_prefix.len();
        let next_byte = body.as_bytes().get(after_name).copied();
        if !matches!(next_byte, Some(b' ' | b'>' | b'/' | b'\t' | b'\n' | b'\r')) {
            pos = after_name;
            continue;
        }
        let Some(open_end_rel) = body[start..].find('>') else {
            break;
        };
        let open_end = start + open_end_rel;
        if body.as_bytes().get(open_end.saturating_sub(1)) == Some(&b'/') {
            items.push(&body[start..=open_end]);
            pos = open_end + 1;
        } else if let Some(close_rel) = body[open_end + 1..].find(&close_tag) {
            let end = open_end + 1 + close_rel + close_tag.len();
            items.push(&body[start..end]);
            pos = end;
        } else {
            break;
        }
    }
    items
}

fn render_cell_with_value(
    col: &str,
    new_row: u32,
    style_attr: Option<&str>,
    val: &TemplateVal,
    escape_formulas: bool,
    prefix: &str,
) -> String {
    let s_part = match style_attr {
        Some(s) => format!(" s=\"{s}\""),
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
            let safe = sanitize_formula_str(&cleaned, escape_formulas);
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

const EMPTY_VAL: TemplateVal = TemplateVal::Empty;

fn resolve_key<'a>(
    key: &str,
    scalars: &'a HashMap<String, TemplateVal>,
    row_scope: Option<(&str, &'a HashMap<String, TemplateVal>)>,
) -> Option<&'a TemplateVal> {
    if let Some((table_name, row_map)) = row_scope {
        let prefix = format!("{table_name}.");
        if let Some(col_key) = key.strip_prefix(&prefix) {
            return Some(row_map.get(col_key).unwrap_or(&EMPTY_VAL));
        }
        if let Some(v) = row_map.get(key) {
            return Some(v);
        }
    }
    scalars.get(key)
}

fn remove_attr(tag: &str, attr_name: &str) -> String {
    if let Some((attr_start, _, val_end)) = find_attr_span(tag, attr_name) {
        let trim_start = if attr_start > 0
            && tag
                .as_bytes()
                .get(attr_start - 1)
                .is_some_and(|b| b.is_ascii_whitespace())
        {
            attr_start - 1
        } else {
            attr_start
        };
        let mut out = String::with_capacity(tag.len());
        out.push_str(&tag[..trim_start]);
        out.push_str(&tag[val_end + 1..]);
        return out;
    }
    tag.to_string()
}

fn col_index_to_letters(index: usize) -> String {
    let mut n = index + 1;
    let mut chars = Vec::new();
    while n > 0 {
        let rem = u8::try_from((n - 1) % 26).unwrap_or(0);
        chars.push((b'A' + rem) as char);
        n = (n - 1) / 26;
    }
    chars.into_iter().rev().collect()
}

fn col_letters_to_index(col: &str) -> usize {
    let mut acc = 0usize;
    for b in col.bytes() {
        if b.is_ascii_alphabetic() {
            acc = acc * 26 + usize::from(b.to_ascii_uppercase() - b'A' + 1);
        }
    }
    acc.saturating_sub(1)
}

fn try_parse_cell_ref_at(formula: &str, start: usize) -> Option<(bool, &str, bool, u32, usize)> {
    let bytes = formula.as_bytes();
    let mut i = start;
    let col_abs = if bytes.get(i) == Some(&b'$') {
        i += 1;
        true
    } else {
        false
    };
    let col_start = i;
    while i < bytes.len() && bytes[i].is_ascii_uppercase() {
        i += 1;
    }
    let col_len = i - col_start;
    if col_len == 0 || col_len > 3 {
        return None;
    }
    let col = &formula[col_start..i];
    if col_letters_to_index(col) >= 16_384 {
        return None;
    }
    let row_abs = if bytes.get(i) == Some(&b'$') {
        i += 1;
        true
    } else {
        false
    };
    let row_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == row_start {
        return None;
    }
    let mut look = i;
    while look < bytes.len() && bytes[look].is_ascii_whitespace() {
        look += 1;
    }
    let next_ok = (i >= bytes.len()
        || (!bytes[i].is_ascii_alphanumeric()
            && bytes[i] != b'_'
            && bytes[i] != b'('
            && bytes[i] != b'!'))
        && bytes.get(look) != Some(&b'(');
    if !next_ok {
        return None;
    }
    let row = formula[row_start..i].parse::<u32>().ok()?;
    if row == 0 || row > 1_048_576 {
        return None;
    }
    Some((col_abs, col, row_abs, row, i))
}

fn try_parse_row_range_at(formula: &str, start: usize) -> Option<(bool, u32, bool, u32, usize)> {
    let bytes = formula.as_bytes();
    let mut i = start;
    let abs1 = if bytes.get(i) == Some(&b'$') {
        i += 1;
        true
    } else {
        false
    };
    let r1_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == r1_start || bytes.get(i) != Some(&b':') {
        return None;
    }
    let r1 = formula[r1_start..i].parse::<u32>().ok()?;
    if r1 == 0 || r1 > 1_048_576 {
        return None;
    }
    i += 1;
    let abs2 = if bytes.get(i) == Some(&b'$') {
        i += 1;
        true
    } else {
        false
    };
    let r2_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == r2_start {
        return None;
    }
    if i < bytes.len()
        && (bytes[i].is_ascii_alphanumeric()
            || matches!(bytes[i], b'_' | b'.' | b'!' | b'(' | b':'))
    {
        return None;
    }
    let r2 = formula[r2_start..i].parse::<u32>().ok()?;
    if r2 == 0 || r2 > 1_048_576 {
        return None;
    }
    Some((abs1, r1, abs2, r2, i))
}

fn shift_relative_formula_refs(formula: &str, row_delta: i64, col_delta: i64) -> String {
    if row_delta == 0 && col_delta == 0 {
        return formula.to_string();
    }
    let bytes = formula.as_bytes();
    let mut out = String::with_capacity(formula.len() + 8);
    let mut i = 0;
    let mut in_quotes = false;
    let mut in_single_quote = false;
    let mut bracket_depth: usize = 0;
    let mut skip_next_ref = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_quotes {
            if b == b'"' {
                in_quotes = false;
                out.push('"');
                i += 1;
            } else if let Some(ch) = formula[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
            continue;
        }
        if in_single_quote {
            if b == b'\'' {
                if bytes.get(i + 1) == Some(&b'\'') {
                    out.push_str("''");
                    i += 2;
                    continue;
                }
                in_single_quote = false;
                out.push('\'');
                i += 1;
                if bytes.get(i) == Some(&b'!') {
                    out.push('!');
                    i += 1;
                    skip_next_ref = true;
                }
            } else if let Some(ch) = formula[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
            continue;
        }
        if bracket_depth > 0 {
            if b == b'[' {
                bracket_depth += 1;
                out.push('[');
                i += 1;
            } else if b == b']' {
                bracket_depth -= 1;
                out.push(']');
                i += 1;
            } else if let Some(ch) = formula[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
            continue;
        }
        if b == b'[' {
            bracket_depth = 1;
            skip_next_ref = false;
            out.push('[');
            i += 1;
            continue;
        }
        if b == b'"' {
            in_quotes = true;
            skip_next_ref = false;
            out.push('"');
            i += 1;
            continue;
        }
        if b == b'\'' {
            in_single_quote = true;
            skip_next_ref = false;
            out.push('\'');
            i += 1;
            continue;
        }
        if b == b'!' {
            out.push('!');
            i += 1;
            skip_next_ref = true;
            continue;
        }
        if b.is_ascii_whitespace() {
            out.push(char::from(b));
            i += 1;
            continue;
        }

        if b == b'$' || b.is_ascii_uppercase() {
            let prev_ok = i == 0
                || (!bytes[i - 1].is_ascii_alphanumeric()
                    && bytes[i - 1] != b'_'
                    && bytes[i - 1] != b'.'
                    && bytes[i - 1] != b'$');
            if prev_ok {
                if let Some((ca, c, ra, r, end)) = try_parse_cell_ref_at(formula, i) {
                    if skip_next_ref {
                        out.push_str(&formula[i..end]);
                        skip_next_ref = false;
                        i = end;
                        continue;
                    }
                    let new_col = if ca {
                        c.to_string()
                    } else {
                        let c_idx = i64::try_from(col_letters_to_index(c)).unwrap_or(0) + col_delta;
                        if !(0..16_384).contains(&c_idx) {
                            out.push_str("#REF!");
                            i = end;
                            continue;
                        }
                        col_index_to_letters(usize::try_from(c_idx).unwrap_or(0))
                    };
                    let new_row = if ra {
                        r
                    } else {
                        let r_val = i64::from(r) + row_delta;
                        if !(1..=1_048_576).contains(&r_val) {
                            out.push_str("#REF!");
                            i = end;
                            continue;
                        }
                        u32::try_from(r_val).unwrap_or(1)
                    };
                    out.push_str(&format_dollar_cell(ca, &new_col, ra, new_row));
                    i = end;
                    continue;
                }
            }
        }
        skip_next_ref = false;
        if let Some(ch) = formula[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn rewrite_formula_refs(
    formula: &str,
    row_map: &RowTransformMap,
    repeating: Option<(u32, u32, u32)>,
) -> String {
    if repeating.is_none() && !row_map.has_shifts() {
        return formula.to_string();
    }
    let map_single = |r: u32, row_abs: bool| -> Option<u32> {
        if let Some((orig_row, first_new, cur_row)) = repeating {
            if r == orig_row {
                return Some(if row_abs { first_new } else { cur_row });
            }
        }
        if let Some(&(first, _)) = row_map.mapped.get(&r) {
            Some(first)
        } else if row_map.deleted.contains(&r) {
            None
        } else {
            Some(shift_row_num(r, row_map.delta_before(r)))
        }
    };
    let bytes = formula.as_bytes();
    let mut out = String::with_capacity(formula.len() + 16);
    let mut i = 0;
    let mut in_quotes = false;
    let mut in_single_quote = false;
    let mut bracket_depth: usize = 0;
    let mut skip_next_ref = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_quotes {
            if b == b'"' {
                in_quotes = false;
                out.push('"');
                i += 1;
            } else if let Some(ch) = formula[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
            continue;
        }
        if in_single_quote {
            if b == b'\'' {
                if bytes.get(i + 1) == Some(&b'\'') {
                    out.push_str("''");
                    i += 2;
                    continue;
                }
                in_single_quote = false;
                out.push('\'');
                i += 1;
                if bytes.get(i) == Some(&b'!') {
                    out.push('!');
                    i += 1;
                    skip_next_ref = true;
                }
            } else if let Some(ch) = formula[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
            continue;
        }

        if bracket_depth > 0 {
            if b == b'[' {
                bracket_depth += 1;
                out.push('[');
                i += 1;
            } else if b == b']' {
                bracket_depth -= 1;
                out.push(']');
                i += 1;
            } else if let Some(ch) = formula[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
            continue;
        }

        if b == b'[' {
            bracket_depth = 1;
            if b == b'$' || b.is_ascii_digit() {
                let prev_ok = i == 0
                    || (!bytes[i - 1].is_ascii_alphanumeric()
                        && bytes[i - 1] != b'_'
                        && bytes[i - 1] != b'.'
                        && bytes[i - 1] != b'$'
                        && bytes[i - 1] != b':');
                if prev_ok {
                    if let Some((ra1, r1, ra2, r2, end)) = try_parse_row_range_at(formula, i) {
                        if skip_next_ref {
                            out.push_str(&formula[i..end]);
                            skip_next_ref = false;
                            i = end;
                            continue;
                        }
                        let (lo, hi) = if r1 <= r2 { (r1, r2) } else { (r2, r1) };
                        let (mapped_lo, mapped_hi) = if let Some((orig_row, first_new, cur_row)) =
                            repeating
                        {
                            let (lo_abs, hi_abs) = if r1 <= r2 { (ra1, ra2) } else { (ra2, ra1) };
                            let nlo = if lo == orig_row {
                                Some(if lo_abs { first_new } else { cur_row })
                            } else {
                                row_map.map_start(lo)
                            };
                            let nhi = if hi == orig_row {
                                Some(if hi_abs { first_new } else { cur_row })
                            } else {
                                row_map.map_end(hi)
                            };
                            (nlo, nhi)
                        } else {
                            (row_map.map_start(lo), row_map.map_end(hi))
                        };
                        if let (Some(nlo), Some(nhi)) = (mapped_lo, mapped_hi) {
                            if nhi >= nlo {
                                let (or1, or2) = if r1 <= r2 { (nlo, nhi) } else { (nhi, nlo) };
                                if ra1 {
                                    out.push('$');
                                }
                                out.push_str(&or1.to_string());
                                out.push(':');
                                if ra2 {
                                    out.push('$');
                                }
                                out.push_str(&or2.to_string());
                            } else {
                                out.push_str("#REF!");
                            }
                        } else {
                            out.push_str("#REF!");
                        }
                        i = end;
                        continue;
                    }
                }
            }

            skip_next_ref = false;
            out.push('[');
            i += 1;
            continue;
        }
        if b == b'"' {
            in_quotes = true;
            if b == b'$' || b.is_ascii_digit() {
                let prev_ok = i == 0
                    || (!bytes[i - 1].is_ascii_alphanumeric()
                        && bytes[i - 1] != b'_'
                        && bytes[i - 1] != b'.'
                        && bytes[i - 1] != b'$'
                        && bytes[i - 1] != b':');
                if prev_ok {
                    if let Some((ra1, r1, ra2, r2, end)) = try_parse_row_range_at(formula, i) {
                        if skip_next_ref {
                            out.push_str(&formula[i..end]);
                            skip_next_ref = false;
                            i = end;
                            continue;
                        }
                        let (lo, hi) = if r1 <= r2 { (r1, r2) } else { (r2, r1) };
                        let (mapped_lo, mapped_hi) = if let Some((orig_row, first_new, cur_row)) =
                            repeating
                        {
                            let (lo_abs, hi_abs) = if r1 <= r2 { (ra1, ra2) } else { (ra2, ra1) };
                            let nlo = if lo == orig_row {
                                Some(if lo_abs { first_new } else { cur_row })
                            } else {
                                row_map.map_start(lo)
                            };
                            let nhi = if hi == orig_row {
                                Some(if hi_abs { first_new } else { cur_row })
                            } else {
                                row_map.map_end(hi)
                            };
                            (nlo, nhi)
                        } else {
                            (row_map.map_start(lo), row_map.map_end(hi))
                        };
                        if let (Some(nlo), Some(nhi)) = (mapped_lo, mapped_hi) {
                            if nhi >= nlo {
                                let (or1, or2) = if r1 <= r2 { (nlo, nhi) } else { (nhi, nlo) };
                                if ra1 {
                                    out.push('$');
                                }
                                out.push_str(&or1.to_string());
                                out.push(':');
                                if ra2 {
                                    out.push('$');
                                }
                                out.push_str(&or2.to_string());
                            } else {
                                out.push_str("#REF!");
                            }
                        } else {
                            out.push_str("#REF!");
                        }
                        i = end;
                        continue;
                    }
                }
            }

            skip_next_ref = false;
            out.push('"');
            i += 1;
            continue;
        }
        if b == b'\'' {
            in_single_quote = true;
            if b == b'$' || b.is_ascii_digit() {
                let prev_ok = i == 0
                    || (!bytes[i - 1].is_ascii_alphanumeric()
                        && bytes[i - 1] != b'_'
                        && bytes[i - 1] != b'.'
                        && bytes[i - 1] != b'$'
                        && bytes[i - 1] != b':');
                if prev_ok {
                    if let Some((ra1, r1, ra2, r2, end)) = try_parse_row_range_at(formula, i) {
                        if skip_next_ref {
                            out.push_str(&formula[i..end]);
                            skip_next_ref = false;
                            i = end;
                            continue;
                        }
                        let (lo, hi) = if r1 <= r2 { (r1, r2) } else { (r2, r1) };
                        let (mapped_lo, mapped_hi) = if let Some((orig_row, first_new, cur_row)) =
                            repeating
                        {
                            let (lo_abs, hi_abs) = if r1 <= r2 { (ra1, ra2) } else { (ra2, ra1) };
                            let nlo = if lo == orig_row {
                                Some(if lo_abs { first_new } else { cur_row })
                            } else {
                                row_map.map_start(lo)
                            };
                            let nhi = if hi == orig_row {
                                Some(if hi_abs { first_new } else { cur_row })
                            } else {
                                row_map.map_end(hi)
                            };
                            (nlo, nhi)
                        } else {
                            (row_map.map_start(lo), row_map.map_end(hi))
                        };
                        if let (Some(nlo), Some(nhi)) = (mapped_lo, mapped_hi) {
                            if nhi >= nlo {
                                let (or1, or2) = if r1 <= r2 { (nlo, nhi) } else { (nhi, nlo) };
                                if ra1 {
                                    out.push('$');
                                }
                                out.push_str(&or1.to_string());
                                out.push(':');
                                if ra2 {
                                    out.push('$');
                                }
                                out.push_str(&or2.to_string());
                            } else {
                                out.push_str("#REF!");
                            }
                        } else {
                            out.push_str("#REF!");
                        }
                        i = end;
                        continue;
                    }
                }
            }

            skip_next_ref = false;
            out.push('\'');
            i += 1;
            continue;
        }
        if b == b'!' {
            out.push('!');
            i += 1;
            skip_next_ref = true;
            continue;
        }
        if b.is_ascii_whitespace() {
            out.push(char::from(b));
            i += 1;
            continue;
        }

        if b == b'$' || b.is_ascii_uppercase() {
            let prev_ok = i == 0
                || (!bytes[i - 1].is_ascii_alphanumeric()
                    && bytes[i - 1] != b'_'
                    && bytes[i - 1] != b'.'
                    && bytes[i - 1] != b'$');
            if prev_ok {
                if let Some((ca1, c1, ra1, r1, end1)) = try_parse_cell_ref_at(formula, i) {
                    if bytes.get(end1) == Some(&b':') {
                        if let Some((ca2, c2, ra2, r2, end2)) =
                            try_parse_cell_ref_at(formula, end1 + 1)
                        {
                            if skip_next_ref {
                                out.push_str(&formula[i..end2]);
                                if b == b'$' || b.is_ascii_digit() {
                                    let prev_ok = i == 0
                                        || (!bytes[i - 1].is_ascii_alphanumeric()
                                            && bytes[i - 1] != b'_'
                                            && bytes[i - 1] != b'.'
                                            && bytes[i - 1] != b'$'
                                            && bytes[i - 1] != b':');
                                    if prev_ok {
                                        if let Some((ra1, r1, ra2, r2, end)) =
                                            try_parse_row_range_at(formula, i)
                                        {
                                            if skip_next_ref {
                                                out.push_str(&formula[i..end]);
                                                skip_next_ref = false;
                                                i = end;
                                                continue;
                                            }
                                            let (lo, hi) =
                                                if r1 <= r2 { (r1, r2) } else { (r2, r1) };
                                            let (mapped_lo, mapped_hi) =
                                                if let Some((orig_row, first_new, cur_row)) =
                                                    repeating
                                                {
                                                    let (lo_abs, hi_abs) = if r1 <= r2 {
                                                        (ra1, ra2)
                                                    } else {
                                                        (ra2, ra1)
                                                    };
                                                    let nlo = if lo == orig_row {
                                                        Some(if lo_abs {
                                                            first_new
                                                        } else {
                                                            cur_row
                                                        })
                                                    } else {
                                                        row_map.map_start(lo)
                                                    };
                                                    let nhi = if hi == orig_row {
                                                        Some(if hi_abs {
                                                            first_new
                                                        } else {
                                                            cur_row
                                                        })
                                                    } else {
                                                        row_map.map_end(hi)
                                                    };
                                                    (nlo, nhi)
                                                } else {
                                                    (row_map.map_start(lo), row_map.map_end(hi))
                                                };
                                            if let (Some(nlo), Some(nhi)) = (mapped_lo, mapped_hi) {
                                                if nhi >= nlo {
                                                    let (or1, or2) = if r1 <= r2 {
                                                        (nlo, nhi)
                                                    } else {
                                                        (nhi, nlo)
                                                    };
                                                    if ra1 {
                                                        out.push('$');
                                                    }
                                                    out.push_str(&or1.to_string());
                                                    out.push(':');
                                                    if ra2 {
                                                        out.push('$');
                                                    }
                                                    out.push_str(&or2.to_string());
                                                } else {
                                                    out.push_str("#REF!");
                                                }
                                            } else {
                                                out.push_str("#REF!");
                                            }
                                            i = end;
                                            continue;
                                        }
                                    }
                                }

                                skip_next_ref = false;
                                i = end2;
                                continue;
                            }
                            let (mapped_r1, mapped_r2) =
                                if let Some((orig_row, first_new, cur_row)) = repeating {
                                    let (lo, hi, swapped) = if r1 <= r2 {
                                        (r1, r2, false)
                                    } else {
                                        (r2, r1, true)
                                    };
                                    let (lo_abs, hi_abs) =
                                        if swapped { (ra2, ra1) } else { (ra1, ra2) };
                                    let nr_lo = if lo == orig_row {
                                        Some(if lo_abs { first_new } else { cur_row })
                                    } else {
                                        row_map.map_start(lo)
                                    };
                                    let nr_hi = if hi == orig_row {
                                        Some(if hi_abs { first_new } else { cur_row })
                                    } else {
                                        row_map.map_end(hi)
                                    };
                                    (nr_lo, nr_hi)
                                } else {
                                    let (lo, hi) = if r1 <= r2 { (r1, r2) } else { (r2, r1) };
                                    (row_map.map_start(lo), row_map.map_end(hi))
                                };
                            if let (Some(new_r1), Some(new_r2)) = (mapped_r1, mapped_r2) {
                                if new_r2 >= new_r1 {
                                    let (out_r1, out_r2) = if r1 <= r2 {
                                        (new_r1, new_r2)
                                    } else {
                                        (new_r2, new_r1)
                                    };
                                    out.push_str(&format_dollar_cell(ca1, c1, ra1, out_r1));
                                    out.push(':');
                                    out.push_str(&format_dollar_cell(ca2, c2, ra2, out_r2));
                                } else {
                                    out.push_str("#REF!");
                                }
                            } else {
                                out.push_str("#REF!");
                            }
                            i = end2;
                            continue;
                        }
                        let mut sheet2_end = end1 + 1;
                        while sheet2_end < bytes.len()
                            && (bytes[sheet2_end].is_ascii_alphanumeric()
                                || matches!(bytes[sheet2_end], b'_' | b'.'))
                        {
                            sheet2_end += 1;
                        }
                        if sheet2_end > end1 + 1 && bytes.get(sheet2_end) == Some(&b'!') {
                            out.push_str(&formula[i..=sheet2_end]);
                            skip_next_ref = true;
                            i = sheet2_end + 1;
                            continue;
                        }
                    }

                    if skip_next_ref {
                        out.push_str(&formula[i..end1]);
                        if b == b'$' || b.is_ascii_digit() {
                            let prev_ok = i == 0
                                || (!bytes[i - 1].is_ascii_alphanumeric()
                                    && bytes[i - 1] != b'_'
                                    && bytes[i - 1] != b'.'
                                    && bytes[i - 1] != b'$'
                                    && bytes[i - 1] != b':');
                            if prev_ok {
                                if let Some((ra1, r1, ra2, r2, end)) =
                                    try_parse_row_range_at(formula, i)
                                {
                                    if skip_next_ref {
                                        out.push_str(&formula[i..end]);
                                        skip_next_ref = false;
                                        i = end;
                                        continue;
                                    }
                                    let (lo, hi) = if r1 <= r2 { (r1, r2) } else { (r2, r1) };
                                    let (mapped_lo, mapped_hi) =
                                        if let Some((orig_row, first_new, cur_row)) = repeating {
                                            let (lo_abs, hi_abs) =
                                                if r1 <= r2 { (ra1, ra2) } else { (ra2, ra1) };
                                            let nlo = if lo == orig_row {
                                                Some(if lo_abs { first_new } else { cur_row })
                                            } else {
                                                row_map.map_start(lo)
                                            };
                                            let nhi = if hi == orig_row {
                                                Some(if hi_abs { first_new } else { cur_row })
                                            } else {
                                                row_map.map_end(hi)
                                            };
                                            (nlo, nhi)
                                        } else {
                                            (row_map.map_start(lo), row_map.map_end(hi))
                                        };
                                    if let (Some(nlo), Some(nhi)) = (mapped_lo, mapped_hi) {
                                        if nhi >= nlo {
                                            let (or1, or2) =
                                                if r1 <= r2 { (nlo, nhi) } else { (nhi, nlo) };
                                            if ra1 {
                                                out.push('$');
                                            }
                                            out.push_str(&or1.to_string());
                                            out.push(':');
                                            if ra2 {
                                                out.push('$');
                                            }
                                            out.push_str(&or2.to_string());
                                        } else {
                                            out.push_str("#REF!");
                                        }
                                    } else {
                                        out.push_str("#REF!");
                                    }
                                    i = end;
                                    continue;
                                }
                            }
                        }

                        skip_next_ref = false;
                        i = end1;
                        continue;
                    }
                    if let Some(new_r) = map_single(r1, ra1) {
                        out.push_str(&format_dollar_cell(ca1, c1, ra1, new_r));
                    } else {
                        out.push_str("#REF!");
                    }
                    i = end1;
                    continue;
                }
            }
        }

        if b == b'$' || b.is_ascii_digit() {
            let prev_ok = i == 0
                || (!bytes[i - 1].is_ascii_alphanumeric()
                    && bytes[i - 1] != b'_'
                    && bytes[i - 1] != b'.'
                    && bytes[i - 1] != b'$'
                    && bytes[i - 1] != b':');
            if prev_ok {
                if let Some((ra1, r1, ra2, r2, end)) = try_parse_row_range_at(formula, i) {
                    if skip_next_ref {
                        out.push_str(&formula[i..end]);
                        skip_next_ref = false;
                        i = end;
                        continue;
                    }
                    let (lo, hi) = if r1 <= r2 { (r1, r2) } else { (r2, r1) };
                    let (mapped_lo, mapped_hi) =
                        if let Some((orig_row, first_new, cur_row)) = repeating {
                            let (lo_abs, hi_abs) = if r1 <= r2 { (ra1, ra2) } else { (ra2, ra1) };
                            let nlo = if lo == orig_row {
                                Some(if lo_abs { first_new } else { cur_row })
                            } else {
                                row_map.map_start(lo)
                            };
                            let nhi = if hi == orig_row {
                                Some(if hi_abs { first_new } else { cur_row })
                            } else {
                                row_map.map_end(hi)
                            };
                            (nlo, nhi)
                        } else {
                            (row_map.map_start(lo), row_map.map_end(hi))
                        };
                    if let (Some(nlo), Some(nhi)) = (mapped_lo, mapped_hi) {
                        if nhi >= nlo {
                            let (or1, or2) = if r1 <= r2 { (nlo, nhi) } else { (nhi, nlo) };
                            if ra1 {
                                out.push('$');
                            }
                            out.push_str(&or1.to_string());
                            out.push(':');
                            if ra2 {
                                out.push('$');
                            }
                            out.push_str(&or2.to_string());
                        } else {
                            out.push_str("#REF!");
                        }
                    } else {
                        out.push_str("#REF!");
                    }
                    i = end;
                    continue;
                }
            }
        }

        skip_next_ref = false;
        if let Some(ch) = formula[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn has_child_tag(xml: &str, tag_name: &str) -> bool {
    let open = format!("<{tag_name}");
    let bytes = xml.as_bytes();
    let mut pos = 0;
    while let Some(rel) = xml[pos..].find(&open) {
        let start = pos + rel;
        let after = start + open.len();
        if matches!(
            bytes.get(after).copied(),
            Some(b'>' | b' ' | b'/' | b'\t' | b'\n' | b'\r')
        ) {
            return true;
        }
        pos = after;
    }
    false
}

fn rewrite_formula_tag_body(
    inner_xml: &str,
    prefix: &str,
    strip_shared: bool,
    rewrite: impl FnOnce(&str) -> String,
) -> String {
    let f_open = format!("<{}", qname(prefix, "f"));
    let f_close = format!("</{}>", qname(prefix, "f"));
    let Some(f_start) = inner_xml.find(&f_open) else {
        return inner_xml.to_string();
    };
    let next_byte = inner_xml.as_bytes().get(f_start + f_open.len()).copied();
    if !matches!(next_byte, Some(b'>' | b' ' | b'/' | b'\t' | b'\n' | b'\r')) {
        return inner_xml.to_string();
    }
    let Some(f_open_end_rel) = inner_xml[f_start..].find('>') else {
        return inner_xml.to_string();
    };
    let f_body_start = f_start + f_open_end_rel + 1;
    if inner_xml.as_bytes().get(f_body_start.saturating_sub(2)) == Some(&b'/') {
        return inner_xml.to_string();
    }
    let Some(f_close_rel) = inner_xml[f_body_start..].find(&f_close) else {
        return inner_xml.to_string();
    };
    let f_body_end = f_body_start + f_close_rel;
    let f_open_tag = &inner_xml[f_start..f_body_start];
    let cleaned_f_open = if strip_shared && extract_attr(f_open_tag, "t") == Some("shared") {
        let s1 = remove_attr(f_open_tag, "t");
        let s2 = remove_attr(&s1, "ref");
        remove_attr(&s2, "si")
    } else {
        f_open_tag.to_string()
    };
    let unescaped_formula = xml_unescape(&inner_xml[f_body_start..f_body_end]);
    let updated_formula = xml_escape_text(&rewrite(&unescaped_formula));
    let mut out = String::with_capacity(inner_xml.len() + 8);
    out.push_str(&inner_xml[..f_start]);
    out.push_str(&cleaned_f_open);
    out.push_str(&updated_formula);
    out.push_str(&inner_xml[f_body_end..]);
    out
}

fn strip_formula_cached_value(inner_xml: &str, prefix: &str) -> String {
    if !has_child_tag(inner_xml, &qname(prefix, "f")) {
        return inner_xml.to_string();
    }
    let v_open = format!("<{}", qname(prefix, "v"));
    let v_close = format!("</{}>", qname(prefix, "v"));
    let mut search_from = 0;
    while let Some(rel) = inner_xml[search_from..].find(&v_open) {
        let v_start = search_from + rel;
        let next_byte = inner_xml.as_bytes().get(v_start + v_open.len()).copied();
        if !matches!(next_byte, Some(b'>' | b' ' | b'/' | b'\t' | b'\n' | b'\r')) {
            search_from = v_start + v_open.len();
            continue;
        }
        let Some(open_end_rel) = inner_xml[v_start..].find('>') else {
            break;
        };
        let open_end = v_start + open_end_rel;
        if inner_xml.as_bytes().get(open_end.saturating_sub(1)) == Some(&b'/') {
            let mut out = String::with_capacity(inner_xml.len());
            out.push_str(&inner_xml[..v_start]);
            out.push_str(&inner_xml[open_end + 1..]);
            return out;
        }
        if let Some(v_end_rel) = inner_xml[open_end + 1..].find(&v_close) {
            let mut out = String::with_capacity(inner_xml.len());
            out.push_str(&inner_xml[..v_start]);
            out.push_str(&inner_xml[open_end + 1 + v_end_rel + v_close.len()..]);
            return out;
        }
        break;
    }
    inner_xml.to_string()
}

fn strip_xml_element_containing(xml: &str, tag_name: &str, needle: &str) -> String {
    let open_prefix = format!("<{tag_name}");
    let close_tag = format!("</{tag_name}>");
    let needle_lower = needle.to_ascii_lowercase();
    let mut out = String::with_capacity(xml.len());
    let mut pos = 0;
    while let Some(rel) = xml[pos..].find(&open_prefix) {
        let start = pos + rel;
        let after_name = start + open_prefix.len();
        if !matches!(
            xml.as_bytes().get(after_name).copied(),
            Some(b' ' | b'\t' | b'\n' | b'\r')
        ) {
            out.push_str(&xml[pos..after_name]);
            pos = after_name;
            continue;
        }
        let Some(open_end_rel) = xml[start..].find('>') else {
            break;
        };
        let open_end = start + open_end_rel;
        let end = if xml.as_bytes().get(open_end.saturating_sub(1)) == Some(&b'/') {
            open_end + 1
        } else if let Some(close_rel) = xml[open_end + 1..].find(&close_tag) {
            open_end + 1 + close_rel + close_tag.len()
        } else {
            break;
        };
        let elem = &xml[start..end];
        if elem.to_ascii_lowercase().contains(&needle_lower) {
            out.push_str(&xml[pos..start]);
        } else {
            out.push_str(&xml[pos..end]);
        }
        pos = end;
    }
    out.push_str(&xml[pos..]);
    out
}

fn extract_shared_formula_master(cell_xml: &str, prefix: &str) -> Option<(String, String)> {
    let f_open = format!("<{}", qname(prefix, "f"));
    let f_close = format!("</{}>", qname(prefix, "f"));
    let f_start = cell_xml.find(&f_open)?;
    let next_byte = cell_xml.as_bytes().get(f_start + f_open.len()).copied();
    if !matches!(next_byte, Some(b'>' | b' ' | b'\t' | b'\n' | b'\r')) {
        return None;
    }
    let f_open_end_rel = cell_xml[f_start..].find('>')?;
    let f_open_tag = &cell_xml[f_start..=f_start + f_open_end_rel];
    if f_open_tag.ends_with("/>") || extract_attr(f_open_tag, "t") != Some("shared") {
        return None;
    }
    let si = extract_attr(f_open_tag, "si")?.to_string();
    let f_body_start = f_start + f_open_end_rel + 1;
    let f_close_rel = cell_xml[f_body_start..].find(&f_close)?;
    let body = xml_unescape(&cell_xml[f_body_start..f_body_start + f_close_rel]);
    if body.is_empty() {
        return None;
    }
    Some((si, body))
}

fn materialize_shared_follower(
    inner_xml: &str,
    prefix: &str,
    orig_row: u32,
    col_idx: usize,
    shared_masters: &HashMap<String, (u32, usize, String)>,
) -> String {
    let f_tag = qname(prefix, "f");
    let f_open = format!("<{f_tag}");
    let Some(f_start) = inner_xml.find(&f_open) else {
        return inner_xml.to_string();
    };
    let next_byte = inner_xml.as_bytes().get(f_start + f_open.len()).copied();
    if !matches!(next_byte, Some(b' ' | b'\t' | b'\n' | b'\r')) {
        return inner_xml.to_string();
    }
    let Some(open_end_rel) = inner_xml[f_start..].find('>') else {
        return inner_xml.to_string();
    };
    let open_end = f_start + open_end_rel;
    let tag_slice = &inner_xml[f_start..=open_end];
    if !tag_slice.ends_with("/>") || extract_attr(tag_slice, "t") != Some("shared") {
        return inner_xml.to_string();
    }
    let Some(si) = extract_attr(tag_slice, "si") else {
        return inner_xml.to_string();
    };
    let Some(&(master_row, master_col, ref master_expr)) = shared_masters.get(si) else {
        return inner_xml.to_string();
    };
    let r_delta = i64::from(orig_row) - i64::from(master_row);
    let c_delta = i64::try_from(col_idx).unwrap_or(0) - i64::try_from(master_col).unwrap_or(0);
    let expr = shift_relative_formula_refs(master_expr, r_delta, c_delta);
    let escaped = xml_escape_text(&expr);
    let mut out = String::with_capacity(inner_xml.len() + escaped.len() + 16);
    out.push_str(&inner_xml[..f_start]);
    out.push_str(&format!("<{f_tag}>{escaped}</{f_tag}>"));
    out.push_str(&inner_xml[open_end + 1..]);
    out
}

#[allow(
    clippy::too_many_arguments,
    reason = "Internal template cell renderer passing immutable context slices"
)]
fn render_cell_xml(
    cell_xml: &str,
    orig_row: u32,
    first_new: u32,
    new_row: u32,
    next_col_idx: &mut usize,
    shared_strings: &[String],
    scalars: &HashMap<String, TemplateVal>,
    row_scope: Option<(&str, &HashMap<String, TemplateVal>)>,
    row_map: &RowTransformMap,
    shared_masters: &HashMap<String, (u32, usize, String)>,
    escape_formulas: bool,
    prefix: &str,
) -> String {
    let Some(open_end) = cell_xml.find('>') else {
        return cell_xml.to_string();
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
    let f_tag = qname(prefix, "f");
    let has_formula = has_child_tag(rest, &f_tag);

    if !has_formula {
        if let Some(text) = extract_cell_text(cell_xml, shared_strings, prefix) {
            let placeholders = extract_placeholders(&text);
            if !placeholders.is_empty() {
                let trimmed = text.trim();
                if placeholders.len() == 1
                    && trimmed.starts_with("{{")
                    && trimmed.ends_with("}}")
                    && trimmed[2..trimmed.len() - 2].trim() == placeholders[0]
                {
                    if let Some(resolved) = resolve_key(placeholders[0], scalars, row_scope) {
                        return render_cell_with_value(
                            col,
                            new_row,
                            style_attr,
                            resolved,
                            escape_formulas,
                            prefix,
                        );
                    }
                }

                if let Some(replaced) = render_interpolated_text(&text, scalars, row_scope) {
                    let val = TemplateVal::Str(replaced);
                    return render_cell_with_value(
                        col,
                        new_row,
                        style_attr,
                        &val,
                        escape_formulas,
                        prefix,
                    );
                }
            }
        }
    }

    let new_ref = format!("{col}{new_row}");
    let mut updated_open = replace_attr_r(open_tag, &new_ref);
    let body = if has_formula {
        updated_open = remove_attr(&updated_open, "t");
        let stripped = strip_formula_cached_value(rest, prefix);
        let materialized = if row_scope.is_some() || row_map.has_shifts() {
            materialize_shared_follower(&stripped, prefix, orig_row, cur_col_idx, shared_masters)
        } else {
            stripped
        };
        if row_scope.is_some() {
            rewrite_formula_tag_body(&materialized, prefix, true, |f| {
                rewrite_formula_refs(f, row_map, Some((orig_row, first_new, new_row)))
            })
        } else if row_map.has_shifts() {
            rewrite_formula_tag_body(&materialized, prefix, true, |f| {
                rewrite_formula_refs(f, row_map, None)
            })
        } else {
            materialized
        }
    } else {
        rest.to_string()
    };
    let mut out = String::with_capacity(updated_open.len() + body.len());
    out.push_str(&updated_open);
    out.push_str(&body);
    out
}

fn render_interpolated_text(
    text: &str,
    scalars: &HashMap<String, TemplateVal>,
    row_scope: Option<(&str, &HashMap<String, TemplateVal>)>,
) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut changed = false;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            break;
        };
        if let Some(inner) = after[..end].find("{{") {
            out.push_str(&rest[..start + 2 + inner]);
            rest = &after[inner..];
            continue;
        }
        let key = after[..end].trim();
        if !key.is_empty() {
            if let Some(resolved) = resolve_key(key, scalars, row_scope) {
                out.push_str(&rest[..start]);
                out.push_str(&resolved.to_display_string());
                rest = &after[end + 2..];
                changed = true;
                continue;
            }
        }
        out.push_str(&rest[..start + 2 + end + 2]);
        rest = &after[end + 2..];
    }
    if !changed {
        return None;
    }
    out.push_str(rest);
    Some(out)
}

fn detect_table_for_row<'a>(
    cells: &[&str],
    shared_strings: &[String],
    tables: &'a HashMap<String, Vec<HashMap<String, TemplateVal>>>,
    prefix: &str,
) -> Option<&'a str> {
    let f_tag = qname(prefix, "f");
    for cell in cells {
        if let Some(open_end) = cell.find('>') {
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

struct RowTransformMap {
    mapped: HashMap<u32, (u32, u32)>,
    deleted: HashSet<u32>,
    deltas: Vec<(u32, i64)>,
}

impl RowTransformMap {
    fn new() -> Self {
        Self {
            mapped: HashMap::new(),
            deleted: HashSet::new(),
            deltas: Vec::new(),
        }
    }

    fn is_empty(&self) -> bool {
        self.mapped.is_empty() && self.deleted.is_empty()
    }

    fn has_shifts(&self) -> bool {
        !self.deleted.is_empty()
            || self
                .mapped
                .iter()
                .any(|(&orig, &(first, last))| first != orig || last != orig)
    }

    fn delta_before(&self, r: u32) -> i64 {
        let mut delta = 0i64;
        for &(orig, d) in &self.deltas {
            if orig < r {
                delta = d;
            } else {
                break;
            }
        }
        delta
    }

    fn map_start(&self, r: u32) -> Option<u32> {
        if let Some(&(first, _)) = self.mapped.get(&r) {
            return Some(first);
        }
        if self.deleted.contains(&r) {
            let mut cand = r.saturating_add(1);
            while cand <= 1_048_576 && self.deleted.contains(&cand) {
                cand += 1;
            }
            if cand > 1_048_576 {
                return None;
            }
            return Some(
                self.mapped
                    .get(&cand)
                    .map(|&(first, _)| first)
                    .unwrap_or_else(|| shift_row_num(cand, self.delta_before(cand))),
            );
        }
        Some(shift_row_num(r, self.delta_before(r)))
    }

    fn map_end(&self, r: u32) -> Option<u32> {
        if let Some(&(_, last)) = self.mapped.get(&r) {
            return Some(last);
        }
        if self.deleted.contains(&r) {
            let mut cand = r.saturating_sub(1);
            while cand >= 1 && self.deleted.contains(&cand) {
                cand -= 1;
            }
            if cand == 0 {
                return None;
            }
            return Some(
                self.mapped
                    .get(&cand)
                    .map(|&(_, last)| last)
                    .unwrap_or_else(|| shift_row_num(cand, self.delta_before(cand))),
            );
        }
        Some(shift_row_num(r, self.delta_before(r)))
    }
}

fn rewrite_merge_cells(tail_xml: &str, row_map: &RowTransformMap, prefix: &str) -> String {
    let mc_tag = qname(prefix, "mergeCells");
    let mc_item_tag = qname(prefix, "mergeCell");
    let mc_open = format!("<{mc_tag}");
    let mc_close = format!("</{mc_tag}>");
    let Some(mc_start) = tail_xml.find(&mc_open) else {
        return tail_xml.to_string();
    };
    let Some(mc_end_rel) = tail_xml[mc_start..].find(&mc_close) else {
        return tail_xml.to_string();
    };
    let mc_end = mc_start + mc_end_rel + mc_close.len();
    let mc_block = &tail_xml[mc_start..mc_end];

    let mut new_merges: Vec<String> = Vec::new();
    for elem in split_elements(mc_block, &mc_item_tag) {
        let Some(ref_val) = extract_attr(elem, "ref") else {
            continue;
        };
        let Some((left_ref, right_ref)) = ref_val.split_once(':') else {
            new_merges.push(elem.to_string());
            continue;
        };
        let (Some((c1, r1)), Some((c2, r2))) =
            (split_cell_ref(left_ref), split_cell_ref(right_ref))
        else {
            new_merges.push(elem.to_string());
            continue;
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
        } else if let (Some(new_r1), Some(new_r2)) = (row_map.map_start(r1), row_map.map_end(r2)) {
            if new_r2 >= new_r1 && !(c1 == c2 && new_r1 == new_r2) {
                new_merges.push(format!(
                    "<{mc_item_tag} ref=\"{c1}{new_r1}:{c2}{new_r2}\"/>"
                ));
            }
        }
    }

    let mut out = String::with_capacity(tail_xml.len() + 64);
    out.push_str(&tail_xml[..mc_start]);
    if !new_merges.is_empty() {
        out.push_str(&format!("<{mc_tag} count=\"{}\">", new_merges.len()));
        for item in &new_merges {
            out.push_str(item);
        }
        out.push_str(&mc_close);
    }
    out.push_str(&tail_xml[mc_end..]);
    out
}

fn rewrite_dimension(head_xml: &str, max_row: u32, has_shifts: bool, prefix: &str) -> String {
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

fn parse_dollar_cell_ref(cell_ref: &str) -> Option<(bool, &str, bool, u32)> {
    let (col_abs, rest) = match cell_ref.strip_prefix('$') {
        Some(r) => (true, r),
        None => (false, cell_ref),
    };
    let split_idx = rest.find(|c: char| !c.is_ascii_alphabetic())?;
    if split_idx == 0 {
        return None;
    }
    let col = &rest[..split_idx];
    let after_col = &rest[split_idx..];
    let (row_abs, row_str) = match after_col.strip_prefix('$') {
        Some(r) => (true, r),
        None => (false, after_col),
    };
    if row_str.is_empty() || !row_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let row = row_str.parse::<u32>().ok()?;
    Some((col_abs, col, row_abs, row))
}

fn format_dollar_cell(col_abs: bool, col: &str, row_abs: bool, row: u32) -> String {
    let c_dollar = if col_abs { "$" } else { "" };
    let r_dollar = if row_abs { "$" } else { "" };
    format!("{c_dollar}{col}{r_dollar}{row}")
}

fn parse_dollar_row_ref(row_ref: &str) -> Option<(bool, u32)> {
    let (row_abs, digits) = match row_ref.strip_prefix('$') {
        Some(r) => (true, r),
        None => (false, row_ref),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let row = digits.parse::<u32>().ok()?;
    if row == 0 || row > 1_048_576 {
        return None;
    }
    Some((row_abs, row))
}

fn shift_a1_range(range_str: &str, row_map: &RowTransformMap) -> Option<String> {
    if row_map.is_empty() {
        return Some(range_str.to_string());
    }
    if let Some((left_ref, right_ref)) = range_str.split_once(':') {
        if let (Some((ra1, r1)), Some((ra2, r2))) = (
            parse_dollar_row_ref(left_ref),
            parse_dollar_row_ref(right_ref),
        ) {
            let new_r1 = row_map.map_start(r1.min(r2))?;
            let new_r2 = row_map.map_end(r1.max(r2))?;
            if new_r2 < new_r1 {
                return None;
            }
            let d1 = if ra1 { "$" } else { "" };
            let d2 = if ra2 { "$" } else { "" };
            return Some(format!("{d1}{new_r1}:{d2}{new_r2}"));
        }
        let (ca1, c1, ra1, r1) = parse_dollar_cell_ref(left_ref)?;
        let (ca2, c2, ra2, r2) = parse_dollar_cell_ref(right_ref)?;
        let new_r1 = row_map.map_start(r1)?;
        let new_r2 = row_map.map_end(r2)?;
        if new_r2 < new_r1 {
            return None;
        }
        Some(format!(
            "{}:{}",
            format_dollar_cell(ca1, c1, ra1, new_r1),
            format_dollar_cell(ca2, c2, ra2, new_r2)
        ))
    } else {
        let (ca1, c1, ra1, r1) = parse_dollar_cell_ref(range_str)?;
        if let Some(&(first, last)) = row_map.mapped.get(&r1) {
            if first == last {
                Some(format_dollar_cell(ca1, c1, ra1, first))
            } else {
                Some(format!(
                    "{}:{}",
                    format_dollar_cell(ca1, c1, ra1, first),
                    format_dollar_cell(ca1, c1, ra1, last)
                ))
            }
        } else if row_map.deleted.contains(&r1) {
            None
        } else {
            let shifted = shift_row_num(r1, row_map.delta_before(r1));
            Some(format_dollar_cell(ca1, c1, ra1, shifted))
        }
    }
}

fn replace_attr_value(tag: &str, attr_name: &str, new_val: &str) -> String {
    if let Some((_, val_start, val_end)) = find_attr_span(tag, attr_name) {
        let mut out = String::with_capacity(tag.len() + new_val.len());
        out.push_str(&tag[..val_start]);
        out.push_str(new_val);
        out.push_str(&tag[val_end..]);
        return out;
    }
    tag.to_string()
}

fn rewrite_tag_attr_ranges(
    xml: &str,
    tag_name: &str,
    attr_name: &str,
    row_map: &RowTransformMap,
) -> String {
    if row_map.is_empty() {
        return xml.to_string();
    }
    let open_prefix = format!("<{tag_name}");
    let mut out = String::with_capacity(xml.len() + 32);
    let mut pos = 0;
    while let Some(rel) = xml[pos..].find(&open_prefix) {
        let start = pos + rel;
        let after_name = start + open_prefix.len();
        let next_byte = xml.as_bytes().get(after_name).copied();
        if !matches!(next_byte, Some(b' ' | b'>' | b'/' | b'\t' | b'\n' | b'\r')) {
            out.push_str(&xml[pos..after_name]);
            pos = after_name;
            continue;
        }
        let Some(open_end_rel) = xml[start..].find('>') else {
            break;
        };
        let open_end = start + open_end_rel;
        let open_tag = &xml[start..=open_end];
        out.push_str(&xml[pos..start]);
        if let Some(raw_ranges) = extract_attr(open_tag, attr_name) {
            let tokens: Vec<&str> = raw_ranges.split_whitespace().collect();
            let shifted: Vec<String> = tokens
                .iter()
                .filter_map(|token| shift_a1_range(token, row_map))
                .collect();
            if !shifted.is_empty() {
                let joined = shifted.join(" ");
                out.push_str(&replace_attr_value(open_tag, attr_name, &joined));
            } else if !(open_tag.ends_with("/>") && !tokens.is_empty()) {
                out.push_str(open_tag);
            }
        } else {
            out.push_str(open_tag);
        }
        pos = open_end + 1;
    }
    out.push_str(&xml[pos..]);
    out
}

fn parse_workbook_sheet_targets(
    workbook_xml: &str,
    rels_xml: &str,
) -> Vec<(String, Option<String>)> {
    let mut rel_targets: HashMap<String, String> = HashMap::new();
    let rel_prefix = detect_xml_prefix(rels_xml, "Relationship")
        .map(|(p, _)| p)
        .unwrap_or("");
    let rel_tag = qname(rel_prefix, "Relationship");
    for elem in split_elements(rels_xml, &rel_tag) {
        if let (Some(id), Some(target)) = (extract_attr(elem, "Id"), extract_attr(elem, "Target")) {
            rel_targets.insert(id.to_string(), resolve_rel_target("xl", target));
        }
    }

    let wb_prefix = detect_xml_prefix(workbook_xml, "sheet")
        .map(|(p, _)| p)
        .unwrap_or("");
    let sheet_tag = qname(wb_prefix, "sheet");
    let mut sheets = Vec::new();
    for elem in split_elements(workbook_xml, &sheet_tag) {
        if let Some(sheet_name) = extract_attr(elem, "name") {
            let rid = extract_attr(elem, "r:id").or_else(|| extract_prefixed_attr(elem, "id"));
            let target = rid.and_then(|id| rel_targets.get(id).cloned());
            sheets.push((xml_unescape(sheet_name), target));
        }
    }
    sheets
}

fn split_outside_single_quotes(input: &str, delim: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut in_quote = false;
    let mut start = 0;
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\'' {
            if in_quote && bytes.get(i + 1) == Some(&b'\'') {
                i += 2;
                continue;
            }
            in_quote = !in_quote;
            i += 1;
            continue;
        }
        if !in_quote && input[i..].starts_with(delim) {
            parts.push(&input[start..i]);
            i += delim.len_utf8();
            start = i;
            continue;
        }
        if let Some(ch) = input[i..].chars().next() {
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    parts.push(&input[start..]);
    parts
}

fn ensure_full_calc_on_load(workbook_xml: &str) -> String {
    let Some((prefix, calc_start)) = detect_xml_prefix(workbook_xml, "calcPr") else {
        return workbook_xml.to_string();
    };
    let _ = prefix;
    let Some(open_end_rel) = workbook_xml[calc_start..].find('>') else {
        return workbook_xml.to_string();
    };
    let open_end = calc_start + open_end_rel;
    let open_tag = &workbook_xml[calc_start..=open_end];
    let updated_tag = if find_attr_span(open_tag, "fullCalcOnLoad").is_some() {
        replace_attr_value(open_tag, "fullCalcOnLoad", "1")
    } else if let Some(prefix_part) = open_tag.strip_suffix("/>") {
        format!("{prefix_part} fullCalcOnLoad=\"1\"/>")
    } else if let Some(prefix_part) = open_tag.strip_suffix('>') {
        format!("{prefix_part} fullCalcOnLoad=\"1\">")
    } else {
        open_tag.to_string()
    };
    let mut out = String::with_capacity(workbook_xml.len() + 24);
    out.push_str(&workbook_xml[..calc_start]);
    out.push_str(&updated_tag);
    out.push_str(&workbook_xml[open_end + 1..]);
    out
}

fn rewrite_workbook_print_areas(
    workbook_xml: &str,
    sheets: &[(String, Option<String>)],
    sheet_row_maps: &HashMap<String, RowTransformMap>,
) -> String {
    if !workbook_xml.contains("_xlnm.Print_Area") && !workbook_xml.contains("_xlnm.Print_Titles") {
        return workbook_xml.to_string();
    }
    let wb_prefix = detect_xml_prefix(workbook_xml, "definedName")
        .map(|(p, _)| p)
        .unwrap_or("");
    let dn_tag = qname(wb_prefix, "definedName");
    let open_prefix = format!("<{dn_tag}");
    let close_tag = format!("</{dn_tag}>");
    let mut out = String::with_capacity(workbook_xml.len() + 32);
    let mut pos = 0;

    while let Some(rel) = workbook_xml[pos..].find(&open_prefix) {
        let start = pos + rel;
        let after_name = start + open_prefix.len();
        let next_byte = workbook_xml.as_bytes().get(after_name).copied();
        if !matches!(next_byte, Some(b' ' | b'>' | b'/' | b'\t' | b'\n' | b'\r')) {
            out.push_str(&workbook_xml[pos..after_name]);
            pos = after_name;
            continue;
        }
        let Some(open_end_rel) = workbook_xml[start..].find('>') else {
            break;
        };
        let open_end = start + open_end_rel;
        let open_tag = &workbook_xml[start..=open_end];
        if open_tag.ends_with("/>") {
            out.push_str(&workbook_xml[pos..=open_end]);
            pos = open_end + 1;
            continue;
        }
        let Some(close_rel) = workbook_xml[open_end + 1..].find(&close_tag) else {
            break;
        };
        let close_start = open_end + 1 + close_rel;
        let elem_end = close_start + close_tag.len();
        out.push_str(&workbook_xml[pos..start]);

        if matches!(
            extract_attr(open_tag, "name"),
            Some("_xlnm.Print_Area" | "_xlnm.Print_Titles")
        ) {
            let local_sheet_id =
                extract_attr(open_tag, "localSheetId").and_then(|s| s.parse::<usize>().ok());
            let body = &workbook_xml[open_end + 1..close_start];
            let unescaped_body = xml_unescape(body);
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
                    if let Some(row_map) = target_path.and_then(|p| sheet_row_maps.get(p)) {
                        if let Some(shifted_range) = shift_a1_range(range_part, row_map) {
                            updated_parts.push(format!("{sheet_prefix}!{shifted_range}"));
                        }
                        continue;
                    }
                }
                updated_parts.push(trimmed.to_string());
            }
            if !updated_parts.is_empty() {
                out.push_str(open_tag);
                out.push_str(&xml_escape_text(&updated_parts.join(",")));
                out.push_str(&close_tag);
            }
        } else {
            out.push_str(&workbook_xml[start..elem_end]);
        }
        pos = elem_end;
    }
    out.push_str(&workbook_xml[pos..]);
    out
}

struct PlannedRow<'a> {
    row_xml: &'a str,
    open_tag: &'a str,
    orig_row: u32,
    is_self_closing: bool,
    cells: Vec<&'a str>,
    table_name: Option<&'a str>,
    first_new: u32,
}

fn transform_worksheet_xml(
    xml: &str,
    shared_strings: &[String],
    scalars: &HashMap<String, TemplateVal>,
    tables: &HashMap<String, Vec<HashMap<String, TemplateVal>>>,
    escape_formulas: bool,
) -> (String, RowTransformMap) {
    let Some((prefix, sd_open_start)) = detect_xml_prefix(xml, "sheetData") else {
        return (xml.to_string(), RowTransformMap::new());
    };
    let Some(sd_open_end_rel) = xml[sd_open_start..].find('>') else {
        return (xml.to_string(), RowTransformMap::new());
    };
    let sd_open_tag = &xml[sd_open_start..=sd_open_start + sd_open_end_rel];
    if sd_open_tag.ends_with("/>") {
        return (xml.to_string(), RowTransformMap::new());
    }
    let sd_body_start = sd_open_start + sd_open_end_rel + 1;
    let sd_close_tag = format!("</{}>", qname(prefix, "sheetData"));
    let Some(sd_close_rel) = xml[sd_body_start..].find(&sd_close_tag) else {
        return (xml.to_string(), RowTransformMap::new());
    };
    let sd_body_end = sd_body_start + sd_close_rel;

    let head = &xml[..sd_open_start];
    let body = &xml[sd_body_start..sd_body_end];
    let tail = &xml[sd_body_end + sd_close_tag.len()..];

    let row_tag = qname(prefix, "row");
    let row_close_tag = format!("</{row_tag}>");
    let cell_tag = qname(prefix, "c");

    let rows = split_elements(body, &row_tag);
    let mut row_map = RowTransformMap::new();
    let mut row_delta: i64 = 0;
    let mut max_out_row: u32 = 0;
    let mut fallback_row_num: u32 = 0;
    let mut planned: Vec<PlannedRow<'_>> = Vec::with_capacity(rows.len());
    let mut shared_masters: HashMap<String, (u32, usize, String)> = HashMap::new();

    for row_xml in rows {
        let Some(open_end) = row_xml.find('>') else {
            planned.push(PlannedRow {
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
            let shifted = shift_row_num(orig_row, row_delta);
            row_map.mapped.insert(orig_row, (shifted, shifted));
            row_map.deltas.push((orig_row, row_delta));
            max_out_row = max_out_row.max(shifted);
            planned.push(PlannedRow {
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

        let inner_end = row_xml.rfind(&row_close_tag).unwrap_or(row_xml.len());
        let inner = &row_xml[open_end + 1..inner_end];
        let cells = split_elements(inner, &cell_tag);
        let mut scan_col_idx = 0usize;
        for &c_xml in &cells {
            let cur_c = if let Some(end_gt) = c_xml.find('>') {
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
            let items = tables.get(tname).map(Vec::as_slice).unwrap_or(&[]);
            let first_new = shift_row_num(orig_row, row_delta);
            if items.is_empty() {
                row_map.deleted.insert(orig_row);
                row_delta -= 1;
                row_map.deltas.push((orig_row, row_delta));
            } else {
                let last_offset = u32::try_from(items.len().saturating_sub(1)).unwrap_or(0);
                let last_new = first_new.saturating_add(last_offset);
                max_out_row = max_out_row.max(last_new);
                row_map.mapped.insert(orig_row, (first_new, last_new));
                let extra = i64::try_from(items.len()).unwrap_or(1) - 1;
                row_delta += extra;
                row_map.deltas.push((orig_row, row_delta));
            }
            planned.push(PlannedRow {
                row_xml,
                open_tag,
                orig_row,
                is_self_closing: false,
                cells,
                table_name: Some(tname),
                first_new,
            });
        } else {
            let cur_row = shift_row_num(orig_row, row_delta);
            row_map.mapped.insert(orig_row, (cur_row, cur_row));
            row_map.deltas.push((orig_row, row_delta));
            max_out_row = max_out_row.max(cur_row);
            planned.push(PlannedRow {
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

    let mut new_body = String::with_capacity(body.len() + 256);
    for plan in planned {
        if plan.open_tag.is_empty() {
            new_body.push_str(plan.row_xml);
            continue;
        }
        if plan.is_self_closing {
            new_body.push_str(&replace_attr_r(plan.open_tag, &plan.first_new.to_string()));
            continue;
        }
        if let Some(table_name) = plan.table_name {
            let items = tables.get(table_name).map(Vec::as_slice).unwrap_or(&[]);
            if items.is_empty() {
                continue;
            }
            for (idx, item_map) in items.iter().enumerate() {
                let offset = u32::try_from(idx).unwrap_or(0);
                let cur_row = plan.first_new.saturating_add(offset);
                let mut next_col_idx = 0usize;
                new_body.push_str(&replace_attr_r(plan.open_tag, &cur_row.to_string()));
                for cell in &plan.cells {
                    new_body.push_str(&render_cell_xml(
                        cell,
                        plan.orig_row,
                        plan.first_new,
                        cur_row,
                        &mut next_col_idx,
                        shared_strings,
                        scalars,
                        Some((table_name, item_map)),
                        &row_map,
                        &shared_masters,
                        escape_formulas,
                        prefix,
                    ));
                }
                new_body.push_str(&row_close_tag);
            }
        } else {
            let cur_row = plan.first_new;
            let mut next_col_idx = 0usize;
            new_body.push_str(&replace_attr_r(plan.open_tag, &cur_row.to_string()));
            for cell in &plan.cells {
                new_body.push_str(&render_cell_xml(
                    cell,
                    plan.orig_row,
                    plan.first_new,
                    cur_row,
                    &mut next_col_idx,
                    shared_strings,
                    scalars,
                    None,
                    &row_map,
                    &shared_masters,
                    escape_formulas,
                    prefix,
                ));
            }
            new_body.push_str(&row_close_tag);
        }
    }

    let new_head = rewrite_dimension(head, max_out_row, row_map.has_shifts(), prefix);
    let mut new_tail = rewrite_merge_cells(tail, &row_map, prefix);
    new_tail = rewrite_tag_attr_ranges(&new_tail, &qname(prefix, "autoFilter"), "ref", &row_map);
    new_tail = rewrite_tag_attr_ranges(
        &new_tail,
        &qname(prefix, "conditionalFormatting"),
        "sqref",
        &row_map,
    );
    new_tail = rewrite_tag_attr_ranges(
        &new_tail,
        &qname(prefix, "dataValidation"),
        "sqref",
        &row_map,
    );
    new_tail = rewrite_tag_attr_ranges(&new_tail, &qname(prefix, "hyperlink"), "ref", &row_map);

    let mut out = String::with_capacity(new_head.len() + new_body.len() + new_tail.len() + 32);
    out.push_str(&new_head);
    out.push_str(sd_open_tag);
    out.push_str(&new_body);
    out.push_str(&sd_close_tag);
    out.push_str(&new_tail);
    (out, row_map)
}

fn shift_row_num(orig: u32, delta: i64) -> u32 {
    let shifted = i64::from(orig) + delta;
    if shifted <= 1 {
        1
    } else {
        u32::try_from(shifted).unwrap_or(1_048_576).min(1_048_576)
    }
}

fn render_template_pure(
    template_bytes: Vec<u8>,
    scalars: &HashMap<String, TemplateVal>,
    tables: &HashMap<String, Vec<HashMap<String, TemplateVal>>>,
    escape_formulas: bool,
) -> Result<Vec<u8>, String> {
    let mut archive = ZipArchive::new(Cursor::new(template_bytes))
        .map_err(|e| format!("Invalid xlsx zip: {e}"))?;

    let mut total_read = 0u64;
    let mut shared_strings = Vec::new();
    let mut workbook_xml_orig: Option<String> = None;
    let mut rels_xml_orig: Option<String> = None;
    let mut worksheet_indices: Vec<(usize, String, String)> = Vec::new();

    let mut entry_index_by_norm: HashMap<String, (usize, String)> = HashMap::new();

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
        if norm == "xl/sharedstrings.xml" {
            let ss_xml = read_entry_string_limited(entry, &raw_name, &mut total_read)?;
            shared_strings = parse_shared_strings(&ss_xml);
        } else if norm == "xl/workbook.xml" {
            workbook_xml_orig = Some(read_entry_string_limited(
                entry,
                &raw_name,
                &mut total_read,
            )?);
        } else if norm == "xl/_rels/workbook.xml.rels" {
            rels_xml_orig = Some(read_entry_string_limited(
                entry,
                &raw_name,
                &mut total_read,
            )?);
        } else if norm.starts_with("xl/worksheets/")
            && norm.ends_with(".xml")
            && !norm.contains("/_rels/")
        {
            worksheet_indices.push((idx, raw_name, norm));
        } else if norm.ends_with(".xml") && !norm.contains("/_rels/") {
            entry_index_by_norm.insert(norm, (idx, raw_name));
        }
    }

    let sheet_targets = match (&workbook_xml_orig, &rels_xml_orig) {
        (Some(wb), Some(rels)) => parse_workbook_sheet_targets(wb, rels),
        _ => Vec::new(),
    };
    let mut seen_sheet_norms: HashSet<String> = worksheet_indices
        .iter()
        .map(|(_, _, norm)| norm.clone())
        .collect();
    for (_, target_opt) in &sheet_targets {
        if let Some(target) = target_opt {
            if !seen_sheet_norms.contains(target) {
                if let Some((idx, raw_name)) = entry_index_by_norm.get(target) {
                    worksheet_indices.push((*idx, raw_name.clone(), target.clone()));
                    seen_sheet_norms.insert(target.clone());
                }
            }
        }
    }

    let mut transformed_sheets: HashMap<String, String> = HashMap::new();
    let mut sheet_row_maps: HashMap<String, RowTransformMap> = HashMap::new();
    for (idx, raw_name, norm) in worksheet_indices {
        let entry = archive
            .by_index(idx)
            .map_err(|e| format!("Failed reading zip entry {idx}: {e}"))?;
        let sheet_xml = read_entry_string_limited(entry, &raw_name, &mut total_read)?;
        let (transformed, row_map) = transform_worksheet_xml(
            &sheet_xml,
            &shared_strings,
            scalars,
            tables,
            escape_formulas,
        );
        transformed_sheets.insert(norm.clone(), transformed);
        sheet_row_maps.insert(norm, row_map);
    }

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

            if norm == "xl/calcchain.xml" {
                continue;
            }

            if norm == "[content_types].xml" {
                let xml = read_entry_string_limited(entry, &name, &mut total_read)?;
                let ct_prefix = detect_xml_prefix(&xml, "Override")
                    .map(|(p, _)| p)
                    .unwrap_or("");
                let override_tag = qname(ct_prefix, "Override");
                let cleaned = strip_xml_element_containing(&xml, &override_tag, "calcChain.xml");
                writer
                    .start_file(&name, options)
                    .map_err(|e| format!("Failed starting {name}: {e}"))?;
                writer
                    .write_all(cleaned.as_bytes())
                    .map_err(|e| format!("Failed writing {name}: {e}"))?;
                continue;
            }

            if norm == "xl/_rels/workbook.xml.rels" {
                let xml = match rels_xml_orig.as_deref() {
                    Some(existing) => existing.to_string(),
                    None => read_entry_string_limited(entry, &name, &mut total_read)?,
                };
                let rel_prefix = detect_xml_prefix(&xml, "Relationship")
                    .map(|(p, _)| p)
                    .unwrap_or("");
                let rel_tag = qname(rel_prefix, "Relationship");
                let cleaned = strip_xml_element_containing(&xml, &rel_tag, "calcChain.xml");
                writer
                    .start_file(&name, options)
                    .map_err(|e| format!("Failed starting {name}: {e}"))?;
                writer
                    .write_all(cleaned.as_bytes())
                    .map_err(|e| format!("Failed writing {name}: {e}"))?;
                continue;
            }

            if norm == "xl/workbook.xml" {
                let xml = match workbook_xml_orig.as_deref() {
                    Some(existing) => existing.to_string(),
                    None => read_entry_string_limited(entry, &name, &mut total_read)?,
                };
                let rewritten = ensure_full_calc_on_load(&rewrite_workbook_print_areas(
                    &xml,
                    &sheet_targets,
                    &sheet_row_maps,
                ));
                writer
                    .start_file(&name, options)
                    .map_err(|e| format!("Failed starting {name}: {e}"))?;
                writer
                    .write_all(rewritten.as_bytes())
                    .map_err(|e| format!("Failed writing {name}: {e}"))?;
                continue;
            }

            if let Some(transformed) = transformed_sheets.get(&norm) {
                writer
                    .start_file(&name, options)
                    .map_err(|e| format!("Failed starting {name}: {e}"))?;
                writer
                    .write_all(transformed.as_bytes())
                    .map_err(|e| format!("Failed writing {name}: {e}"))?;
            } else {
                let raw = read_entry_bytes_limited(entry, &name, &mut total_read)?;
                writer
                    .start_file(&name, options)
                    .map_err(|e| format!("Failed starting {name}: {e}"))?;
                writer
                    .write_all(&raw)
                    .map_err(|e| format!("Failed writing {name}: {e}"))?;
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

    let output =
        without_gvl(move || render_template_pure(raw_bytes, &scalars, &tables, escape_formulas))
            .map_err(|msg| {
                if msg.starts_with("Invalid xlsx zip") {
                    file_err(ruby, msg)
                } else {
                    oxcel_err(ruby, msg)
                }
            })?;

    Ok(ruby.str_from_slice(&output))
}
