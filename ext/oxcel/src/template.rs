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
use crate::gvl::without_gvl_checked;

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

fn percent_decode_path(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| raw.to_string())
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn resolve_rel_target(base_dir: &str, target: &str) -> String {
    let decoded = percent_decode_path(&xml_unescape(target));
    let unified = decoded.replace('\\', "/");
    if let Some(abs) = unified.strip_prefix('/') {
        normalize_zip_path(abs)
    } else if base_dir.is_empty() {
        normalize_zip_path(&unified)
    } else {
        normalize_zip_path(&format!("{base_dir}/{unified}"))
    }
}

fn find_tag_end(xml: &str, start: usize) -> Option<usize> {
    let bytes = xml.as_bytes();
    let mut i = start;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn find_next_tag(xml: &str, from: usize, tag_name: &str) -> Option<usize> {
    let open_prefix = format!("<{tag_name}");
    let bytes = xml.as_bytes();
    let mut pos = from;
    while pos < bytes.len() {
        let rel = xml[pos..].find('<')?;
        let lt = pos + rel;
        let rest = &xml[lt..];
        if rest.starts_with("<!--") {
            if let Some(end) = rest.find("-->") {
                pos = lt + end + 3;
                continue;
            }
            return None;
        }
        if rest.starts_with("<![CDATA[") {
            if let Some(end) = rest.find("]]>") {
                pos = lt + end + 3;
                continue;
            }
            return None;
        }
        if rest.starts_with("<?") {
            if let Some(end) = rest.find("?>") {
                pos = lt + end + 2;
                continue;
            }
            return None;
        }
        if rest.starts_with(&open_prefix) {
            let after = lt + open_prefix.len();
            if matches!(
                bytes.get(after).copied(),
                Some(b' ' | b'>' | b'/' | b'\t' | b'\n' | b'\r')
            ) {
                return Some(lt);
            }
        }
        let end = find_tag_end(xml, lt + 1)?;
        pos = end + 1;
    }
    None
}

fn find_close_tag(xml: &str, from: usize, close_tag: &str) -> Option<usize> {
    let bytes = xml.as_bytes();
    let mut pos = from;
    while pos < bytes.len() {
        let rel = xml[pos..].find('<')?;
        let lt = pos + rel;
        let rest = &xml[lt..];
        if rest.starts_with("<!--") {
            if let Some(end) = rest.find("-->") {
                pos = lt + end + 3;
                continue;
            }
            return None;
        }
        if rest.starts_with("<![CDATA[") {
            if let Some(end) = rest.find("]]>") {
                pos = lt + end + 3;
                continue;
            }
            return None;
        }
        if rest.starts_with(close_tag) {
            return Some(lt);
        }
        let end = find_tag_end(xml, lt + 1)?;
        pos = end + 1;
    }
    None
}

fn unwrap_cdata(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(inner) = trimmed
        .strip_prefix("<![CDATA[")
        .and_then(|s| s.strip_suffix("]]>"))
    {
        return inner.to_string();
    }
    xml_unescape(raw)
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
pub(crate) enum TemplateVal {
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
    let bytes = cell_ref.as_bytes();
    let mut split_idx = 0;
    while split_idx < bytes.len() && bytes[split_idx].is_ascii_alphabetic() {
        split_idx += 1;
    }
    if split_idx == 0 || split_idx > 3 || split_idx >= bytes.len() {
        return None;
    }
    let col = &cell_ref[..split_idx];
    if col_letters_to_index(col) >= 16_384 {
        return None;
    }
    let row_str = &cell_ref[split_idx..];
    if !row_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let row = row_str.parse::<u32>().ok()?;
    if row == 0 || row > 1_048_576 {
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
    let tag_name = open_tag.strip_prefix('<').unwrap_or(open_tag);
    let mut search_from = 0;
    while let Some(start) = find_next_tag(xml, search_from, tag_name) {
        let open_end = find_tag_end(xml, start)?;
        if xml.as_bytes().get(open_end.saturating_sub(1)) == Some(&b'/') {
            search_from = open_end + 1;
            continue;
        }
        let after_open = open_end + 1;
        let end = find_close_tag(xml, after_open, close_tag)?;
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

fn find_placeholder_spans(text: &str) -> Vec<(usize, usize, &str)> {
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

fn extract_placeholders(text: &str) -> Vec<&str> {
    find_placeholder_spans(text)
        .into_iter()
        .filter_map(|(_, _, key)| if key.is_empty() { None } else { Some(key) })
        .collect()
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
    let close_tag = format!("</{tag_name}>");
    let mut pos = 0;

    while let Some(start) = find_next_tag(body, pos, tag_name) {
        let Some(open_end) = find_tag_end(body, start) else {
            break;
        };
        if body.as_bytes().get(open_end.saturating_sub(1)) == Some(&b'/') {
            items.push(&body[start..=open_end]);
            pos = open_end + 1;
        } else if let Some(close_start) = find_close_tag(body, open_end + 1, &close_tag) {
            let end = close_start + close_tag.len();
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
            acc = acc
                .saturating_mul(26)
                .saturating_add(usize::from(b.to_ascii_uppercase() - b'A' + 1));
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
    while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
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

fn is_unquoted_sheet_char(ch: char) -> bool {
    !matches!(
        ch,
        ' ' | '\t'
            | '\n'
            | '\r'
            | '+'
            | '-'
            | '*'
            | '/'
            | '^'
            | '&'
            | '='
            | '<'
            | '>'
            | '('
            | ')'
            | ','
            | ';'
            | ':'
            | '['
            | ']'
            | '"'
            | '\''
            | '!'
            | '{'
            | '}'
    )
}

fn scan_unquoted_sheet_prefix(formula: &str, start: usize) -> Option<(Option<&str>, usize)> {
    let bytes = formula.as_bytes();
    if start > 0 {
        let prev = bytes[start - 1];
        if prev.is_ascii_alphanumeric() || matches!(prev, b'_' | b'.' | b'$' | b'!' | b'\'' | b']')
        {
            return None;
        }
    }
    let mut end1 = start;
    for (off, ch) in formula[start..].char_indices() {
        if is_unquoted_sheet_char(ch) {
            end1 = start + off + ch.len_utf8();
        } else {
            break;
        }
    }
    if end1 == start {
        return None;
    }
    if bytes.get(end1) == Some(&b'!') {
        return Some((Some(&formula[start..end1]), end1 + 1));
    }
    if bytes.get(end1) == Some(&b':') {
        let mut end2 = end1 + 1;
        for (off, ch) in formula[end1 + 1..].char_indices() {
            if is_unquoted_sheet_char(ch) {
                end2 = end1 + 1 + off + ch.len_utf8();
            } else {
                break;
            }
        }
        if end2 > end1 + 1 && bytes.get(end2) == Some(&b'!') {
            return Some((None, end2 + 1));
        }
    }
    None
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
            out.push('[');
            i += 1;
            continue;
        }
        if b == b'"' {
            in_quotes = true;
            out.push('"');
            i += 1;
            continue;
        }
        if b == b'\'' {
            in_single_quote = true;
            out.push('\'');
            i += 1;
            continue;
        }
        if b == b'!' {
            out.push('!');
            i += 1;
            continue;
        }
        if b.is_ascii_whitespace() {
            out.push(char::from(b));
            i += 1;
            continue;
        }

        if let Some((_, prefix_end)) = scan_unquoted_sheet_prefix(formula, i) {
            out.push_str(&formula[i..prefix_end]);
            i = prefix_end;
            continue;
        }

        if b == b'$' || b.is_ascii_alphabetic() {
            let prev_ok = i == 0
                || (!bytes[i - 1].is_ascii_alphanumeric()
                    && bytes[i - 1] != b'_'
                    && bytes[i - 1] != b'.'
                    && bytes[i - 1] != b'$');
            if prev_ok {
                if let Some((ca, c, ra, r, end)) = try_parse_cell_ref_at(formula, i) {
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
        if b == b'$' || b.is_ascii_digit() {
            let prev_ok = i == 0
                || (!bytes[i - 1].is_ascii_alphanumeric()
                    && bytes[i - 1] != b'_'
                    && bytes[i - 1] != b'.'
                    && bytes[i - 1] != b'$'
                    && bytes[i - 1] != b':');
            if prev_ok {
                if let Some((ra1, r1, ra2, r2, end)) = try_parse_row_range_at(formula, i) {
                    let nr1 = if ra1 {
                        Some(r1)
                    } else {
                        let v = i64::from(r1) + row_delta;
                        if (1..=1_048_576).contains(&v) {
                            u32::try_from(v).ok()
                        } else {
                            None
                        }
                    };
                    let nr2 = if ra2 {
                        Some(r2)
                    } else {
                        let v = i64::from(r2) + row_delta;
                        if (1..=1_048_576).contains(&v) {
                            u32::try_from(v).ok()
                        } else {
                            None
                        }
                    };
                    if let (Some(o1), Some(o2)) = (nr1, nr2) {
                        if ra1 {
                            out.push('$');
                        }
                        out.push_str(&o1.to_string());
                        out.push(':');
                        if ra2 {
                            out.push('$');
                        }
                        out.push_str(&o2.to_string());
                    } else {
                        out.push_str("#REF!");
                    }
                    i = end;
                    continue;
                }
            }
        }
        if let Some(ch) = formula[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

type ResolvedSheetRef<'a> = (&'a RowTransformMap, Option<(u32, u32, u32)>);

enum PendingSheet {
    Current,
    Skip,
    Target(String),
}

fn rewrite_formula_refs(
    formula: &str,
    row_map: &RowTransformMap,
    current_sheet_lower: Option<&str>,
    all_sheet_maps: Option<&HashMap<String, RowTransformMap>>,
    repeating: Option<(u32, u32, u32)>,
) -> String {
    let any_sheet_shifts = row_map.has_shifts()
        || all_sheet_maps.is_some_and(|m| m.values().any(RowTransformMap::has_shifts));
    if repeating.is_none() && !any_sheet_shifts {
        return formula.to_string();
    }

    let bytes = formula.as_bytes();
    let mut out = String::with_capacity(formula.len() + 16);
    let mut i = 0;
    let mut in_quotes = false;
    let mut bracket_depth: usize = 0;
    let mut pending = PendingSheet::Current;

    let map_single_on = |target_map: &RowTransformMap,
                         target_rep: Option<(u32, u32, u32)>,
                         r: u32,
                         row_abs: bool|
     -> Option<u32> {
        if let Some((orig_row, first_new, cur_row)) = target_rep {
            if r == orig_row {
                return Some(if row_abs { first_new } else { cur_row });
            }
        }
        if let Some(&(first, _)) = target_map.mapped.get(&r) {
            Some(first)
        } else if target_map.deleted.contains(&r) {
            None
        } else {
            Some(shift_row_num(r, target_map.delta_before(r)))
        }
    };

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
            pending = PendingSheet::Current;
            out.push('[');
            i += 1;
            continue;
        }
        if b == b'"' {
            in_quotes = true;
            pending = PendingSheet::Current;
            out.push('"');
            i += 1;
            continue;
        }
        if b == b'\'' {
            let start = i;
            let mut j = i + 1;
            let mut unquoted = String::new();
            while j < bytes.len() {
                if bytes[j] == b'\'' {
                    if bytes.get(j + 1) == Some(&b'\'') {
                        unquoted.push('\'');
                        j += 2;
                        continue;
                    }
                    j += 1;
                    break;
                } else if let Some(ch) = formula[j..].chars().next() {
                    unquoted.push(ch);
                    j += ch.len_utf8();
                } else {
                    break;
                }
            }
            if bytes.get(j) == Some(&b'!') {
                out.push_str(&formula[start..=j]);
                i = j + 1;
                if unquoted.contains(':') || unquoted.contains('[') {
                    pending = PendingSheet::Skip;
                } else {
                    pending = PendingSheet::Target(unquoted.to_lowercase());
                }
            } else {
                out.push_str(&formula[start..j]);
                i = j;
                pending = PendingSheet::Current;
            }
            continue;
        }
        if b == b'!' {
            out.push('!');
            i += 1;
            pending = PendingSheet::Skip;
            continue;
        }
        if b.is_ascii_whitespace() {
            out.push(char::from(b));
            i += 1;
            continue;
        }

        if matches!(pending, PendingSheet::Current) {
            if let Some((sheet_opt, prefix_end)) = scan_unquoted_sheet_prefix(formula, i) {
                out.push_str(&formula[i..prefix_end]);
                i = prefix_end;
                pending = match sheet_opt {
                    Some(name) => PendingSheet::Target(name.to_lowercase()),
                    None => PendingSheet::Skip,
                };
                continue;
            }
        }

        if b == b'$' || b.is_ascii_alphabetic() {
            let prev_ok = i == 0
                || (!bytes[i - 1].is_ascii_alphanumeric()
                    && bytes[i - 1] != b'_'
                    && bytes[i - 1] != b'.'
                    && bytes[i - 1] != b'$');
            if prev_ok {
                if let Some((ca1, c1, ra1, r1, end1)) = try_parse_cell_ref_at(formula, i) {
                    let resolved: Option<ResolvedSheetRef<'_>> = match &pending {
                        PendingSheet::Current => Some((row_map, repeating)),
                        PendingSheet::Skip => None,
                        PendingSheet::Target(target_lower) => {
                            let is_self = current_sheet_lower == Some(target_lower.as_str());
                            if is_self {
                                Some((row_map, repeating))
                            } else {
                                all_sheet_maps
                                    .and_then(|m| m.get(target_lower.as_str()))
                                    .map(|m| (m, None))
                            }
                        }
                    };
                    let target_sheet_name = match &pending {
                        PendingSheet::Target(s) => Some(s.clone()),
                        _ => None,
                    };
                    pending = PendingSheet::Current;

                    if bytes.get(end1) == Some(&b':') {
                        let mut rhs_start = end1 + 1;
                        let mut rhs_prefix = "";
                        if let Some(ref expected_sheet) = target_sheet_name {
                            if bytes.get(rhs_start) == Some(&b'\'') {
                                let mut j = rhs_start + 1;
                                let mut unescaped = String::new();
                                while j < bytes.len() {
                                    if bytes[j] == b'\'' {
                                        if bytes.get(j + 1) == Some(&b'\'') {
                                            unescaped.push('\'');
                                            j += 2;
                                            continue;
                                        }
                                        j += 1;
                                        break;
                                    }
                                    if let Some(ch) = formula[j..].chars().next() {
                                        unescaped.push(ch);
                                        j += ch.len_utf8();
                                    } else {
                                        break;
                                    }
                                }
                                if bytes.get(j) == Some(&b'!')
                                    && unescaped.to_lowercase() == *expected_sheet
                                {
                                    rhs_prefix = &formula[rhs_start..=j];
                                    rhs_start = j + 1;
                                }
                            } else if let Some((Some(rhs_sheet), after_bang)) =
                                scan_unquoted_sheet_prefix(formula, rhs_start)
                            {
                                if rhs_sheet.to_lowercase() == *expected_sheet {
                                    rhs_prefix = &formula[rhs_start..after_bang];
                                    rhs_start = after_bang;
                                }
                            }
                        }
                        if let Some((ca2, c2, ra2, r2, end2)) =
                            try_parse_cell_ref_at(formula, rhs_start)
                        {
                            let Some((t_map, t_rep)) = resolved else {
                                out.push_str(&formula[i..end2]);
                                i = end2;
                                continue;
                            };
                            if t_rep.is_none() && !t_map.has_shifts() {
                                out.push_str(&formula[i..end2]);
                                i = end2;
                                continue;
                            }
                            let (lo, hi, swapped) = if r1 <= r2 {
                                (r1, r2, false)
                            } else {
                                (r2, r1, true)
                            };
                            let (mapped_r1, mapped_r2) =
                                if let Some((orig_row, first_new, cur_row)) = t_rep {
                                    let (lo_abs, hi_abs) =
                                        if swapped { (ra2, ra1) } else { (ra1, ra2) };
                                    let nr_lo = if lo == orig_row {
                                        Some(if lo_abs { first_new } else { cur_row })
                                    } else {
                                        t_map.map_start(lo)
                                    };
                                    let nr_hi = if hi == orig_row {
                                        Some(if hi_abs { first_new } else { cur_row })
                                    } else {
                                        t_map.map_end(hi)
                                    };
                                    (nr_lo, nr_hi)
                                } else {
                                    (t_map.map_start(lo), t_map.map_end(hi))
                                };
                            if let (Some(new_r1), Some(new_r2)) = (mapped_r1, mapped_r2) {
                                if new_r2 >= new_r1 {
                                    let (out_r1, out_r2) = if !swapped {
                                        (new_r1, new_r2)
                                    } else {
                                        (new_r2, new_r1)
                                    };
                                    out.push_str(&format_dollar_cell(ca1, c1, ra1, out_r1));
                                    out.push(':');
                                    out.push_str(rhs_prefix);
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
                    }

                    let Some((t_map, t_rep)) = resolved else {
                        out.push_str(&formula[i..end1]);
                        i = end1;
                        continue;
                    };
                    if t_rep.is_none() && !t_map.has_shifts() {
                        out.push_str(&formula[i..end1]);
                        i = end1;
                        continue;
                    }
                    if let Some(new_r) = map_single_on(t_map, t_rep, r1, ra1) {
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
                    let resolved: Option<ResolvedSheetRef<'_>> = match &pending {
                        PendingSheet::Current => Some((row_map, repeating)),
                        PendingSheet::Skip => None,
                        PendingSheet::Target(target_lower) => {
                            let is_self = current_sheet_lower == Some(target_lower.as_str());
                            if is_self {
                                Some((row_map, repeating))
                            } else {
                                all_sheet_maps
                                    .and_then(|m| m.get(target_lower.as_str()))
                                    .map(|m| (m, None))
                            }
                        }
                    };
                    pending = PendingSheet::Current;
                    let Some((t_map, t_rep)) = resolved else {
                        out.push_str(&formula[i..end]);
                        i = end;
                        continue;
                    };
                    if t_rep.is_none() && !t_map.has_shifts() {
                        out.push_str(&formula[i..end]);
                        i = end;
                        continue;
                    }
                    let (lo, hi) = if r1 <= r2 { (r1, r2) } else { (r2, r1) };
                    let (mapped_lo, mapped_hi) = if let Some((orig_row, first_new, cur_row)) = t_rep
                    {
                        let (lo_abs, hi_abs) = if r1 <= r2 { (ra1, ra2) } else { (ra2, ra1) };
                        let nlo = if lo == orig_row {
                            Some(if lo_abs { first_new } else { cur_row })
                        } else {
                            t_map.map_start(lo)
                        };
                        let nhi = if hi == orig_row {
                            Some(if hi_abs { first_new } else { cur_row })
                        } else {
                            t_map.map_end(hi)
                        };
                        (nlo, nhi)
                    } else {
                        (t_map.map_start(lo), t_map.map_end(hi))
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

        pending = PendingSheet::Current;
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
    find_next_tag(xml, 0, tag_name).is_some()
}

struct FormulaCellCtx<'a> {
    cell_col: &'a str,
    orig_row: u32,
    new_row: u32,
    is_repeating: bool,
}

fn rewrite_formula_tag_body(
    inner_xml: &str,
    prefix: &str,
    strip_shared: bool,
    row_map: &RowTransformMap,
    cell_ctx: &FormulaCellCtx<'_>,
    rewrite: impl FnOnce(&str) -> String,
) -> String {
    let f_tag = qname(prefix, "f");
    let f_close = format!("</{f_tag}>");
    let Some(f_start) = find_next_tag(inner_xml, 0, &f_tag) else {
        return inner_xml.to_string();
    };
    let Some(f_open_end) = find_tag_end(inner_xml, f_start) else {
        return inner_xml.to_string();
    };
    let f_body_start = f_open_end + 1;
    let f_open_tag = &inner_xml[f_start..f_body_start];
    if f_open_tag.ends_with("/>") {
        if matches!(extract_attr(f_open_tag, "t"), Some("array" | "dataTable")) {
            let updated = rewrite_array_or_datatable_attrs(f_open_tag, row_map, cell_ctx);
            let mut out = String::with_capacity(inner_xml.len() + 8);
            out.push_str(&inner_xml[..f_start]);
            out.push_str(&updated);
            out.push_str(&inner_xml[f_body_start..]);
            return out;
        }
        return inner_xml.to_string();
    }
    let Some(f_body_end) = find_close_tag(inner_xml, f_body_start, &f_close) else {
        return inner_xml.to_string();
    };
    let f_type = extract_attr(f_open_tag, "t");
    let cleaned_f_open = if strip_shared && f_type == Some("shared") {
        let s1 = remove_attr(f_open_tag, "t");
        let s2 = remove_attr(&s1, "ref");
        remove_attr(&s2, "si")
    } else if matches!(f_type, Some("array" | "dataTable")) {
        rewrite_array_or_datatable_attrs(f_open_tag, row_map, cell_ctx)
    } else {
        f_open_tag.to_string()
    };
    let unescaped_formula = unwrap_cdata(&inner_xml[f_body_start..f_body_end]);
    let updated_formula = xml_escape_text(&rewrite(&unescaped_formula));
    let mut out = String::with_capacity(inner_xml.len() + 8);
    out.push_str(&inner_xml[..f_start]);
    out.push_str(&cleaned_f_open);
    out.push_str(&updated_formula);
    out.push_str(&inner_xml[f_body_end..]);
    out
}

fn rewrite_array_or_datatable_attrs(
    tag: &str,
    row_map: &RowTransformMap,
    cell_ctx: &FormulaCellCtx<'_>,
) -> String {
    let mut updated = tag.to_string();
    for attr in ["ref", "r1", "r2"] {
        if let Some(raw_val) = extract_attr(&updated, attr).map(str::to_string) {
            let next_val = if attr == "ref" && cell_ctx.is_repeating {
                if let Some((ca, c, ra, r)) = parse_dollar_cell_ref(&raw_val) {
                    if r == cell_ctx.orig_row {
                        Some(format_dollar_cell(
                            ca,
                            if c.eq_ignore_ascii_case(cell_ctx.cell_col) {
                                cell_ctx.cell_col
                            } else {
                                c
                            },
                            ra,
                            cell_ctx.new_row,
                        ))
                    } else {
                        shift_a1_range(&raw_val, row_map)
                    }
                } else if let Some((lhs, rhs)) = raw_val.split_once(':') {
                    match (parse_dollar_cell_ref(lhs), parse_dollar_cell_ref(rhs)) {
                        (Some((ca1, c1, ra1, r1)), Some((ca2, c2, ra2, r2)))
                            if r1 == cell_ctx.orig_row && r2 == cell_ctx.orig_row =>
                        {
                            Some(format!(
                                "{}:{}",
                                format_dollar_cell(ca1, c1, ra1, cell_ctx.new_row),
                                format_dollar_cell(ca2, c2, ra2, cell_ctx.new_row),
                            ))
                        }
                        _ => shift_a1_range(&raw_val, row_map),
                    }
                } else {
                    shift_a1_range(&raw_val, row_map)
                }
            } else {
                shift_a1_range(&raw_val, row_map)
            };
            if let Some(shifted) = next_val {
                updated = replace_attr_value(&updated, attr, &shifted);
            }
        }
    }
    updated
}

fn strip_formula_cached_value(inner_xml: &str, prefix: &str) -> String {
    if !has_child_tag(inner_xml, &qname(prefix, "f")) {
        return inner_xml.to_string();
    }
    let v_tag = qname(prefix, "v");
    let v_close = format!("</{v_tag}>");
    if let Some(v_start) = find_next_tag(inner_xml, 0, &v_tag) {
        if let Some(open_end) = find_tag_end(inner_xml, v_start) {
            if inner_xml.as_bytes().get(open_end.saturating_sub(1)) == Some(&b'/') {
                let mut out = String::with_capacity(inner_xml.len());
                out.push_str(&inner_xml[..v_start]);
                out.push_str(&inner_xml[open_end + 1..]);
                return out;
            }
            if let Some(v_end) = find_close_tag(inner_xml, open_end + 1, &v_close) {
                let mut out = String::with_capacity(inner_xml.len());
                out.push_str(&inner_xml[..v_start]);
                out.push_str(&inner_xml[v_end + v_close.len()..]);
                return out;
            }
        }
    }
    inner_xml.to_string()
}

fn strip_xml_element_containing(xml: &str, tag_name: &str, needle: &str) -> String {
    let close_tag = format!("</{tag_name}>");
    let needle_lower = needle.to_ascii_lowercase();
    let mut out = String::with_capacity(xml.len());
    let mut pos = 0;
    while let Some(start) = find_next_tag(xml, pos, tag_name) {
        let Some(open_end) = find_tag_end(xml, start) else {
            break;
        };
        let end = if xml.as_bytes().get(open_end.saturating_sub(1)) == Some(&b'/') {
            open_end + 1
        } else if let Some(close_start) = find_close_tag(xml, open_end + 1, &close_tag) {
            close_start + close_tag.len()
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
    let f_tag = qname(prefix, "f");
    let f_close = format!("</{f_tag}>");
    let f_start = find_next_tag(cell_xml, 0, &f_tag)?;
    let f_open_end = find_tag_end(cell_xml, f_start)?;
    let f_open_tag = &cell_xml[f_start..=f_open_end];
    if f_open_tag.ends_with("/>") || extract_attr(f_open_tag, "t") != Some("shared") {
        return None;
    }
    let si = extract_attr(f_open_tag, "si")?.to_string();
    let f_body_start = f_open_end + 1;
    let f_close_pos = find_close_tag(cell_xml, f_body_start, &f_close)?;
    let body = unwrap_cdata(&cell_xml[f_body_start..f_close_pos]);
    if body.trim().is_empty() {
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
    let f_close = format!("</{f_tag}>");
    let Some(f_start) = find_next_tag(inner_xml, 0, &f_tag) else {
        return inner_xml.to_string();
    };
    let Some(open_end) = find_tag_end(inner_xml, f_start) else {
        return inner_xml.to_string();
    };
    let tag_slice = &inner_xml[f_start..=open_end];
    if extract_attr(tag_slice, "t") != Some("shared") {
        return inner_xml.to_string();
    }
    let replace_end = if tag_slice.ends_with("/>") {
        open_end + 1
    } else if let Some(close_pos) = find_close_tag(inner_xml, open_end + 1, &f_close) {
        if !inner_xml[open_end + 1..close_pos].trim().is_empty() {
            return inner_xml.to_string();
        }
        close_pos + f_close.len()
    } else {
        return inner_xml.to_string();
    };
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
    out.push_str(&inner_xml[replace_end..]);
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
    has_table_rows: bool,
    current_sheet_lower: Option<&str>,
    all_sheet_maps: &HashMap<String, RowTransformMap>,
    shared_masters: &HashMap<String, (u32, usize, String)>,
    escape_formulas: bool,
    prefix: &str,
) -> String {
    let Some(open_end) = find_tag_end(cell_xml, 0) else {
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
                    && !trimmed.starts_with("{{{")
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
        let any_shifts = row_map.has_shifts()
            || has_table_rows
            || all_sheet_maps.values().any(RowTransformMap::has_shifts);
        let materialized = if row_scope.is_some() || any_shifts {
            materialize_shared_follower(&stripped, prefix, orig_row, cur_col_idx, shared_masters)
        } else {
            stripped
        };
        if row_scope.is_some() {
            let cell_ctx = FormulaCellCtx {
                cell_col: col,
                orig_row,
                new_row,
                is_repeating: true,
            };
            rewrite_formula_tag_body(&materialized, prefix, true, row_map, &cell_ctx, |f| {
                rewrite_formula_refs(
                    f,
                    row_map,
                    current_sheet_lower,
                    Some(all_sheet_maps),
                    Some((orig_row, first_new, new_row)),
                )
            })
        } else if any_shifts {
            let cell_ctx = FormulaCellCtx {
                cell_col: col,
                orig_row,
                new_row,
                is_repeating: false,
            };
            rewrite_formula_tag_body(&materialized, prefix, true, row_map, &cell_ctx, |f| {
                rewrite_formula_refs(f, row_map, current_sheet_lower, Some(all_sheet_maps), None)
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

fn detect_table_for_row<'a>(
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

struct RowTransformMap {
    mapped: HashMap<u32, (u32, u32)>,
    deleted: HashSet<u32>,
    deltas: Vec<(u32, i64)>,
    has_shifts_flag: bool,
}

impl RowTransformMap {
    fn new() -> Self {
        Self {
            mapped: HashMap::new(),
            deleted: HashSet::new(),
            deltas: Vec::new(),
            has_shifts_flag: false,
        }
    }

    fn record_mapped(&mut self, orig: u32, first: u32, last: u32, row_delta: i64) {
        if first != orig || last != orig {
            self.has_shifts_flag = true;
        }
        self.mapped.insert(orig, (first, last));
        self.record_delta(orig, row_delta);
    }

    fn record_deleted(&mut self, orig: u32, row_delta: i64) {
        self.has_shifts_flag = true;
        self.deleted.insert(orig);
        self.record_delta(orig, row_delta);
    }

    fn record_delta(&mut self, orig: u32, row_delta: i64) {
        if self.deltas.last().map(|&(_, d)| d) != Some(row_delta) {
            self.deltas.push((orig, row_delta));
        }
    }

    fn is_empty(&self) -> bool {
        self.mapped.is_empty() && self.deleted.is_empty()
    }

    fn has_shifts(&self) -> bool {
        self.has_shifts_flag
    }

    fn delta_before(&self, r: u32) -> i64 {
        let idx = self.deltas.partition_point(|&(orig, _)| orig < r);
        if idx == 0 {
            0
        } else {
            self.deltas[idx - 1].1
        }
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

fn parse_dollar_col_ref(col_ref: &str) -> Option<&str> {
    let letters = col_ref.strip_prefix('$').unwrap_or(col_ref);
    if letters.is_empty() || letters.len() > 3 || !letters.bytes().all(|b| b.is_ascii_alphabetic())
    {
        return None;
    }
    if col_letters_to_index(letters) >= 16_384 {
        return None;
    }
    Some(letters)
}

fn is_whole_col_range(range_str: &str) -> bool {
    if let Some((left, right)) = range_str.split_once(':') {
        parse_dollar_col_ref(left).is_some() && parse_dollar_col_ref(right).is_some()
    } else {
        false
    }
}

fn shift_a1_range(range_str: &str, row_map: &RowTransformMap) -> Option<String> {
    if is_whole_col_range(range_str) {
        return Some(range_str.to_string());
    }
    if row_map.is_empty() || !row_map.has_shifts() {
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
        let new_r1 = row_map.map_start(r1.min(r2))?;
        let new_r2 = row_map.map_end(r1.max(r2))?;
        if new_r2 < new_r1 {
            return None;
        }
        let (or1, or2) = if r1 <= r2 {
            (new_r1, new_r2)
        } else {
            (new_r2, new_r1)
        };
        Some(format!(
            "{}:{}",
            format_dollar_cell(ca1, c1, ra1, or1),
            format_dollar_cell(ca2, c2, ra2, or2)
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

fn shift_space_separated_ranges(raw_ranges: &str, row_map: &RowTransformMap) -> Option<String> {
    let tokens: Vec<&str> = raw_ranges.split_whitespace().collect();
    if tokens.is_empty() {
        return Some(String::new());
    }
    let shifted: Vec<String> = tokens
        .iter()
        .filter_map(|token| shift_a1_range(token, row_map))
        .collect();
    if shifted.is_empty() {
        None
    } else {
        Some(shifted.join(" "))
    }
}

fn rewrite_inner_formula_tags(
    xml: &str,
    tag_name: &str,
    row_map: &RowTransformMap,
    current_sheet_lower: Option<&str>,
    all_sheet_maps: &HashMap<String, RowTransformMap>,
) -> String {
    let close_tag = format!("</{tag_name}>");
    let mut out = String::with_capacity(xml.len() + 16);
    let mut pos = 0;
    while let Some(start) = find_next_tag(xml, pos, tag_name) {
        let Some(open_end) = find_tag_end(xml, start) else {
            break;
        };
        out.push_str(&xml[pos..start]);
        let open_tag = &xml[start..=open_end];
        if open_tag.ends_with("/>") {
            out.push_str(open_tag);
            pos = open_end + 1;
            continue;
        }
        let body_start = open_end + 1;
        let Some(close_pos) = find_close_tag(xml, body_start, &close_tag) else {
            out.push_str(&xml[start..]);
            return out;
        };
        let raw_expr = unwrap_cdata(&xml[body_start..close_pos]);
        let rewritten = rewrite_formula_refs(
            &raw_expr,
            row_map,
            current_sheet_lower,
            Some(all_sheet_maps),
            None,
        );
        out.push_str(open_tag);
        out.push_str(&xml_escape_text(&rewritten));
        out.push_str(&close_tag);
        pos = close_pos + close_tag.len();
    }
    out.push_str(&xml[pos..]);
    out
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
    let mut out = String::with_capacity(xml.len() + 32);
    let mut pos = 0;
    while let Some(start) = find_next_tag(xml, pos, tag_name) {
        let Some(open_end) = find_tag_end(xml, start) else {
            break;
        };
        let open_tag = &xml[start..=open_end];
        out.push_str(&xml[pos..start]);
        let (elem_end, body_opt) = if open_tag.ends_with("/>") {
            (open_end + 1, None)
        } else if let Some(close_pos) = find_close_tag(xml, open_end + 1, &close_tag) {
            (
                close_pos + close_tag.len(),
                Some(&xml[open_end + 1..close_pos]),
            )
        } else {
            (open_end + 1, None)
        };

        if let Some(raw_ranges) = extract_attr(open_tag, attr_name) {
            if let Some(joined) = shift_space_separated_ranges(raw_ranges, row_map) {
                out.push_str(&replace_attr_value(open_tag, attr_name, &joined));
                if let Some(body) = body_opt {
                    out.push_str(body);
                    out.push_str(&close_tag);
                }
            }
        } else {
            out.push_str(&xml[start..elem_end]);
        }
        pos = elem_end;
    }
    out.push_str(&xml[pos..]);
    out
}

fn rewrite_auto_filter(xml: &str, row_map: &RowTransformMap, prefix: &str) -> String {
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

fn rewrite_conditional_formattings(
    xml: &str,
    row_map: &RowTransformMap,
    current_sheet_lower: Option<&str>,
    all_sheet_maps: &HashMap<String, RowTransformMap>,
    prefix: &str,
) -> String {
    let any_shifts =
        row_map.has_shifts() || all_sheet_maps.values().any(RowTransformMap::has_shifts);
    if !any_shifts {
        return xml.to_string();
    }
    let cf_tag = qname(prefix, "conditionalFormatting");
    let cf_close = format!("</{cf_tag}>");
    let formula_tag = qname(prefix, "formula");
    let mut out = String::with_capacity(xml.len() + 32);
    let mut pos = 0;
    while let Some(start) = find_next_tag(xml, pos, &cf_tag) {
        let Some(open_end) = find_tag_end(xml, start) else {
            break;
        };
        let open_tag = &xml[start..=open_end];
        out.push_str(&xml[pos..start]);
        if open_tag.ends_with("/>") {
            if let Some(raw_sqref) = extract_attr(open_tag, "sqref") {
                if let Some(joined) = shift_space_separated_ranges(raw_sqref, row_map) {
                    out.push_str(&replace_attr_value(open_tag, "sqref", &joined));
                }
            } else {
                out.push_str(open_tag);
            }
            pos = open_end + 1;
            continue;
        }
        let Some(close_pos) = find_close_tag(xml, open_end + 1, &cf_close) else {
            out.push_str(&xml[start..]);
            return out;
        };
        let elem_end = close_pos + cf_close.len();
        let body = &xml[open_end + 1..close_pos];
        if let Some(raw_sqref) = extract_attr(open_tag, "sqref") {
            if let Some(joined) = shift_space_separated_ranges(raw_sqref, row_map) {
                out.push_str(&replace_attr_value(open_tag, "sqref", &joined));
                let updated_body = rewrite_inner_formula_tags(
                    body,
                    &formula_tag,
                    row_map,
                    current_sheet_lower,
                    all_sheet_maps,
                );
                out.push_str(&updated_body);
                out.push_str(&cf_close);
            }
        } else {
            out.push_str(open_tag);
            let updated_body = rewrite_inner_formula_tags(
                body,
                &formula_tag,
                row_map,
                current_sheet_lower,
                all_sheet_maps,
            );
            out.push_str(&updated_body);
            out.push_str(&cf_close);
        }
        pos = elem_end;
    }
    out.push_str(&xml[pos..]);
    out
}

fn rewrite_data_validations(
    xml: &str,
    row_map: &RowTransformMap,
    current_sheet_lower: Option<&str>,
    all_sheet_maps: &HashMap<String, RowTransformMap>,
    prefix: &str,
) -> String {
    let any_shifts =
        row_map.has_shifts() || all_sheet_maps.values().any(RowTransformMap::has_shifts);
    if !any_shifts {
        return xml.to_string();
    }
    let dvs_tag = qname(prefix, "dataValidations");
    let dvs_close = format!("</{dvs_tag}>");
    let dv_tag = qname(prefix, "dataValidation");
    let dv_close = format!("</{dv_tag}>");
    let f1_tag = qname(prefix, "formula1");
    let f2_tag = qname(prefix, "formula2");

    let Some(start) = find_next_tag(xml, 0, &dvs_tag) else {
        return xml.to_string();
    };
    let Some(open_end) = find_tag_end(xml, start) else {
        return xml.to_string();
    };
    let container_open = &xml[start..=open_end];
    if container_open.ends_with("/>") {
        return xml.to_string();
    }
    let Some(close_pos) = find_close_tag(xml, open_end + 1, &dvs_close) else {
        return xml.to_string();
    };
    let container_body = &xml[open_end + 1..close_pos];
    let mut kept = Vec::new();

    for elem in split_elements(container_body, &dv_tag) {
        let Some(dv_open_end) = find_tag_end(elem, 0) else {
            continue;
        };
        let dv_open = &elem[..=dv_open_end];
        let shifted_open = if let Some(raw_sqref) = extract_attr(dv_open, "sqref") {
            let Some(joined) = shift_space_separated_ranges(raw_sqref, row_map) else {
                continue;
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
    }

    let mut out = String::with_capacity(xml.len() + 32);
    out.push_str(&xml[..start]);
    if !kept.is_empty() {
        let updated_open = if find_attr_span(container_open, "count").is_some() {
            replace_attr_value(container_open, "count", &kept.len().to_string())
        } else {
            container_open.to_string()
        };
        out.push_str(&updated_open);
        for item in &kept {
            out.push_str(item);
        }
        out.push_str(&dvs_close);
    }
    out.push_str(&xml[close_pos + dvs_close.len()..]);
    out
}

fn rewrite_hyperlinks(
    xml: &str,
    row_map: &RowTransformMap,
    current_sheet_lower: Option<&str>,
    all_sheet_maps: &HashMap<String, RowTransformMap>,
    prefix: &str,
) -> String {
    let any_shifts =
        row_map.has_shifts() || all_sheet_maps.values().any(RowTransformMap::has_shifts);
    if !any_shifts {
        return xml.to_string();
    }
    let hs_tag = qname(prefix, "hyperlinks");
    let hs_close = format!("</{hs_tag}>");
    let h_tag = qname(prefix, "hyperlink");
    let Some(start) = find_next_tag(xml, 0, &hs_tag) else {
        return xml.to_string();
    };
    let Some(open_end) = find_tag_end(xml, start) else {
        return xml.to_string();
    };
    let container_open = &xml[start..=open_end];
    if container_open.ends_with("/>") {
        return xml.to_string();
    }
    let Some(close_pos) = find_close_tag(xml, open_end + 1, &hs_close) else {
        return xml.to_string();
    };
    let container_body = &xml[open_end + 1..close_pos];
    let mut kept = Vec::new();
    for elem in split_elements(container_body, &h_tag) {
        let Some(h_open_end) = find_tag_end(elem, 0) else {
            continue;
        };
        let h_open = &elem[..=h_open_end];
        let mut updated_open = if let Some(raw_ref) = extract_attr(h_open, "ref") {
            let Some(joined) = shift_space_separated_ranges(raw_ref, row_map) else {
                continue;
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
                updated_open =
                    replace_attr_value(&updated_open, "location", &xml_escape_text(&shifted_loc));
            }
        }
        updated_open.push_str(&elem[h_open_end + 1..]);
        kept.push(updated_open);
    }
    let mut out = String::with_capacity(xml.len() + 16);
    out.push_str(&xml[..start]);
    if !kept.is_empty() {
        out.push_str(container_open);
        for item in &kept {
            out.push_str(item);
        }
        out.push_str(&hs_close);
    }
    out.push_str(&xml[close_pos + hs_close.len()..]);
    out
}

fn rewrite_row_breaks(xml: &str, row_map: &RowTransformMap, prefix: &str) -> String {
    if !row_map.has_shifts() {
        return xml.to_string();
    }
    let rb_tag = qname(prefix, "rowBreaks");
    let rb_close = format!("</{rb_tag}>");
    let brk_tag = qname(prefix, "brk");
    let Some(start) = find_next_tag(xml, 0, &rb_tag) else {
        return xml.to_string();
    };
    let Some(open_end) = find_tag_end(xml, start) else {
        return xml.to_string();
    };
    let container_open = &xml[start..=open_end];
    if container_open.ends_with("/>") {
        return xml.to_string();
    }
    let Some(close_pos) = find_close_tag(xml, open_end + 1, &rb_close) else {
        return xml.to_string();
    };
    let container_body = &xml[open_end + 1..close_pos];
    let mut kept = Vec::new();
    let mut manual_count = 0usize;
    for elem in split_elements(container_body, &brk_tag) {
        let Some(b_open_end) = find_tag_end(elem, 0) else {
            continue;
        };
        let b_open = &elem[..=b_open_end];
        if let Some(raw_id) = extract_attr(b_open, "id") {
            if let Ok(orig_id) = raw_id.parse::<u32>() {
                if orig_id >= 1 {
                    let Some(new_id) = row_map.map_end(orig_id) else {
                        continue;
                    };
                    if extract_attr(b_open, "man") == Some("1") {
                        manual_count += 1;
                    }
                    let mut item = replace_attr_value(b_open, "id", &new_id.to_string());
                    item.push_str(&elem[b_open_end + 1..]);
                    kept.push(item);
                    continue;
                }
            }
        }
        if extract_attr(b_open, "man") == Some("1") {
            manual_count += 1;
        }
        kept.push(elem.to_string());
    }
    let mut out = String::with_capacity(xml.len() + 16);
    out.push_str(&xml[..start]);
    if !kept.is_empty() {
        let mut updated_open = if find_attr_span(container_open, "count").is_some() {
            replace_attr_value(container_open, "count", &kept.len().to_string())
        } else {
            container_open.to_string()
        };
        if find_attr_span(&updated_open, "manualBreakCount").is_some() {
            updated_open =
                replace_attr_value(&updated_open, "manualBreakCount", &manual_count.to_string());
        }
        out.push_str(&updated_open);
        for item in &kept {
            out.push_str(item);
        }
        out.push_str(&rb_close);
    }
    out.push_str(&xml[close_pos + rb_close.len()..]);
    out
}

fn rewrite_x14_extensions(
    xml: &str,
    row_map: &RowTransformMap,
    current_sheet_lower: Option<&str>,
    all_sheet_maps: &HashMap<String, RowTransformMap>,
) -> String {
    let any_shifts =
        row_map.has_shifts() || all_sheet_maps.values().any(RowTransformMap::has_shifts);
    if !any_shifts || (!xml.contains("xm:sqref") && !xml.contains("xm:f")) {
        return xml.to_string();
    }
    let mut updated =
        rewrite_inner_formula_tags(xml, "xm:f", row_map, current_sheet_lower, all_sheet_maps);
    if row_map.has_shifts() && updated.contains("xm:sqref") {
        let close_tag = "</xm:sqref>";
        let mut out = String::with_capacity(updated.len() + 16);
        let mut pos = 0;
        while let Some(start) = find_next_tag(&updated, pos, "xm:sqref") {
            let Some(open_end) = find_tag_end(&updated, start) else {
                break;
            };
            out.push_str(&updated[pos..start]);
            let open_tag = &updated[start..=open_end];
            if open_tag.ends_with("/>") {
                out.push_str(open_tag);
                pos = open_end + 1;
                continue;
            }
            let Some(close_pos) = find_close_tag(&updated, open_end + 1, close_tag) else {
                out.push_str(&updated[start..]);
                return out;
            };
            let raw_sqref = xml_unescape(&updated[open_end + 1..close_pos]);
            out.push_str(open_tag);
            if let Some(joined) = shift_space_separated_ranges(&raw_sqref, row_map) {
                out.push_str(&xml_escape_text(&joined));
            } else {
                out.push_str(&updated[open_end + 1..close_pos]);
            }
            out.push_str(close_tag);
            pos = close_pos + close_tag.len();
        }
        out.push_str(&updated[pos..]);
        updated = out;
    }
    updated
}

struct PackageRel {
    id: String,
    rel_type: String,
    target: String,
    external: bool,
}

fn parse_relationships(rels_xml: &str, base_dir: &str) -> Vec<PackageRel> {
    let rel_prefix = detect_xml_prefix(rels_xml, "Relationship")
        .map(|(p, _)| p)
        .unwrap_or("");
    let rel_tag = qname(rel_prefix, "Relationship");
    let mut out = Vec::new();
    for elem in split_elements(rels_xml, &rel_tag) {
        let (Some(id), Some(target)) = (extract_attr(elem, "Id"), extract_attr(elem, "Target"))
        else {
            continue;
        };
        let rel_type = extract_attr(elem, "Type")
            .map(xml_unescape)
            .unwrap_or_default();
        let external =
            extract_attr(elem, "TargetMode").is_some_and(|m| m.eq_ignore_ascii_case("external"));
        let resolved = if external {
            target.to_string()
        } else {
            resolve_rel_target(base_dir, target)
        };
        out.push(PackageRel {
            id: id.to_string(),
            rel_type,
            target: resolved,
            external,
        });
    }
    out
}

fn parent_dir_of(norm_path: &str) -> &str {
    match norm_path.rfind('/') {
        Some(idx) => &norm_path[..idx],
        None => "",
    }
}

fn rels_path_for(norm_path: &str) -> String {
    match norm_path.rfind('/') {
        Some(idx) => format!("{}/_rels/{}.rels", &norm_path[..idx], &norm_path[idx + 1..]),
        None => format!("_rels/{norm_path}.rels"),
    }
}

fn parse_workbook_sheet_targets(
    workbook_xml: &str,
    rels: &[PackageRel],
) -> Vec<(String, Option<String>)> {
    let mut rel_targets: HashMap<&str, &str> = HashMap::new();
    for r in rels {
        if !r.external {
            rel_targets.insert(r.id.as_str(), r.target.as_str());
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
            let target = rid.and_then(|id| rel_targets.get(id).map(|&s| s.to_string()));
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
    if let Some((_, calc_start)) = detect_xml_prefix(workbook_xml, "calcPr") {
        let Some(open_end) = find_tag_end(workbook_xml, calc_start) else {
            return workbook_xml.to_string();
        };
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

fn rewrite_workbook_defined_names(
    workbook_xml: &str,
    sheets: &[(String, Option<String>)],
    sheet_row_maps_by_path: &HashMap<String, RowTransformMap>,
    sheet_row_maps_by_name: &HashMap<String, RowTransformMap>,
) -> String {
    let any_shifts = sheet_row_maps_by_path
        .values()
        .any(RowTransformMap::has_shifts);
    if !any_shifts {
        return workbook_xml.to_string();
    }
    let Some((wb_prefix, _)) = detect_xml_prefix(workbook_xml, "definedName") else {
        return workbook_xml.to_string();
    };
    let dn_tag = qname(wb_prefix, "definedName");
    let close_tag = format!("</{dn_tag}>");
    let empty_map = RowTransformMap::new();
    let mut out = String::with_capacity(workbook_xml.len() + 32);
    let mut pos = 0;

    while let Some(start) = find_next_tag(workbook_xml, pos, &dn_tag) {
        let Some(open_end) = find_tag_end(workbook_xml, start) else {
            break;
        };
        let open_tag = &workbook_xml[start..=open_end];
        if open_tag.ends_with("/>") {
            out.push_str(&workbook_xml[pos..=open_end]);
            pos = open_end + 1;
            continue;
        }
        let Some(close_start) = find_close_tag(workbook_xml, open_end + 1, &close_tag) else {
            break;
        };
        let elem_end = close_start + close_tag.len();
        out.push_str(&workbook_xml[pos..start]);

        let dn_name = extract_attr(open_tag, "name");
        let local_sheet_id =
            extract_attr(open_tag, "localSheetId").and_then(|s| s.parse::<usize>().ok());
        let body = &workbook_xml[open_end + 1..close_start];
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
                    if let Some(row_map) = target_path.and_then(|p| sheet_row_maps_by_path.get(p)) {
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
            let local_sheet = local_sheet_id.and_then(|idx| sheets.get(idx));
            let local_map = local_sheet
                .and_then(|(_, p)| p.as_ref())
                .and_then(|p| sheet_row_maps_by_path.get(p))
                .unwrap_or(&empty_map);
            let local_name_lower = local_sheet.map(|(n, _)| n.to_lowercase());
            let rewritten = rewrite_formula_refs(
                &unescaped_body,
                local_map,
                local_name_lower.as_deref(),
                Some(sheet_row_maps_by_name),
                None,
            );
            out.push_str(open_tag);
            out.push_str(&xml_escape_text(&rewritten));
            out.push_str(&close_tag);
        }
        pos = elem_end;
    }
    out.push_str(&workbook_xml[pos..]);
    out
}

fn rewrite_table_xml(xml: &str, row_map: &RowTransformMap) -> Option<String> {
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
    let updated_root = if let Some(raw_ref) = extract_attr(open_tag, "ref") {
        let shifted = shift_space_separated_ranges(raw_ref, row_map)?;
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

fn strip_table_part_from_sheet(sheet_xml: &str, rel_id: &str) -> String {
    let prefix = detect_xml_prefix(sheet_xml, "worksheet")
        .map(|(p, _)| p)
        .unwrap_or("");
    let tps_tag = qname(prefix, "tableParts");
    let tps_close = format!("</{tps_tag}>");
    let tp_tag = qname(prefix, "tablePart");
    let Some(start) = find_next_tag(sheet_xml, 0, &tps_tag) else {
        return sheet_xml.to_string();
    };
    let Some(open_end) = find_tag_end(sheet_xml, start) else {
        return sheet_xml.to_string();
    };
    let open_tag = &sheet_xml[start..=open_end];
    if open_tag.ends_with("/>") {
        return sheet_xml.to_string();
    }
    let Some(close_pos) = find_close_tag(sheet_xml, open_end + 1, &tps_close) else {
        return sheet_xml.to_string();
    };
    let body = &sheet_xml[open_end + 1..close_pos];
    let mut kept = Vec::new();
    for elem in split_elements(body, &tp_tag) {
        let Some(el_end) = find_tag_end(elem, 0) else {
            continue;
        };
        let el_open = &elem[..=el_end];
        let id = extract_attr(el_open, "r:id").or_else(|| extract_attr(el_open, "id"));
        if id == Some(rel_id) {
            continue;
        }
        kept.push(elem);
    }
    let mut out = String::with_capacity(sheet_xml.len());
    out.push_str(&sheet_xml[..start]);
    if !kept.is_empty() {
        let new_open = if find_attr_span(open_tag, "count").is_some() {
            replace_attr_value(open_tag, "count", &kept.len().to_string())
        } else {
            open_tag.to_string()
        };
        out.push_str(&new_open);
        for item in kept {
            out.push_str(item);
        }
        out.push_str(&tps_close);
    }
    out.push_str(&sheet_xml[close_pos + tps_close.len()..]);
    out
}

fn strip_vml_deleted_shapes(xml: &str, row_map: &RowTransformMap) -> String {
    if row_map.deleted.is_empty() {
        return xml.to_string();
    }
    let mut updated = xml.to_string();
    for shape_tag in ["v:shape", "shape"] {
        let close_tag = format!("</{shape_tag}>");
        let mut out = String::with_capacity(updated.len());
        let mut pos = 0;
        while let Some(start) = find_next_tag(&updated, pos, shape_tag) {
            let Some(open_end) = find_tag_end(&updated, start) else {
                break;
            };
            let open_tag = &updated[start..=open_end];
            let elem_end = if open_tag.ends_with("/>") {
                open_end + 1
            } else if let Some(close_pos) = find_close_tag(&updated, open_end + 1, &close_tag) {
                close_pos + close_tag.len()
            } else {
                break;
            };
            let elem = &updated[start..elem_end];
            let mut is_deleted = false;
            for row_tag in ["x:Row", "Row"] {
                if let Some(r_start) = find_next_tag(elem, 0, row_tag) {
                    if let Some(r_open_end) = find_tag_end(elem, r_start) {
                        let r_close = format!("</{row_tag}>");
                        if let Some(r_close_pos) = find_close_tag(elem, r_open_end + 1, &r_close) {
                            if let Ok(r0) = elem[r_open_end + 1..r_close_pos].trim().parse::<u32>()
                            {
                                if row_map.deleted.contains(&r0.saturating_add(1)) {
                                    is_deleted = true;
                                }
                            }
                            break;
                        }
                    }
                }
            }
            out.push_str(&updated[pos..start]);
            if !is_deleted {
                out.push_str(elem);
            }
            pos = elem_end;
        }
        out.push_str(&updated[pos..]);
        updated = out;
    }
    updated
}

fn rewrite_comments_xml(xml: &str, row_map: &RowTransformMap, local_tag: &str) -> String {
    if !row_map.has_shifts() {
        return xml.to_string();
    }
    let prefix = detect_xml_prefix(xml, local_tag)
        .map(|(p, _)| p)
        .unwrap_or("");
    let tag = qname(prefix, local_tag);
    rewrite_tag_attr_ranges(xml, &tag, "ref", row_map)
}

fn rewrite_vml_drawing(xml: &str, row_map: &RowTransformMap) -> String {
    if !row_map.has_shifts() {
        return xml.to_string();
    }
    let mut updated = strip_vml_deleted_shapes(xml, row_map);
    for tag in ["x:Row", "Row"] {
        let close_tag = format!("</{tag}>");
        let mut out = String::with_capacity(updated.len());
        let mut pos = 0;
        while let Some(start) = find_next_tag(&updated, pos, tag) {
            let Some(open_end) = find_tag_end(&updated, start) else {
                break;
            };
            let Some(close_pos) = find_close_tag(&updated, open_end + 1, &close_tag) else {
                break;
            };
            out.push_str(&updated[pos..=open_end]);
            let body = updated[open_end + 1..close_pos].trim();
            if let Ok(r0) = body.parse::<u32>() {
                if let Some(new_r1) = row_map.map_start(r0.saturating_add(1)) {
                    out.push_str(&new_r1.saturating_sub(1).to_string());
                } else {
                    out.push_str(body);
                }
            } else {
                out.push_str(&updated[open_end + 1..close_pos]);
            }
            out.push_str(&close_tag);
            pos = close_pos + close_tag.len();
        }
        out.push_str(&updated[pos..]);
        updated = out;
    }
    for tag in ["x:Anchor", "Anchor"] {
        let close_tag = format!("</{tag}>");
        let mut out = String::with_capacity(updated.len());
        let mut pos = 0;
        while let Some(start) = find_next_tag(&updated, pos, tag) {
            let Some(open_end) = find_tag_end(&updated, start) else {
                break;
            };
            let Some(close_pos) = find_close_tag(&updated, open_end + 1, &close_tag) else {
                break;
            };
            out.push_str(&updated[pos..=open_end]);
            let body = &updated[open_end + 1..close_pos];
            let mut parts: Vec<String> = body.split(',').map(|s| s.trim().to_string()).collect();
            if parts.len() == 8 {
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
                out.push_str(&parts.join(", "));
            } else {
                out.push_str(body);
            }
            out.push_str(&close_tag);
            pos = close_pos + close_tag.len();
        }
        out.push_str(&updated[pos..]);
        updated = out;
    }
    updated
}

fn rewrite_drawing_xml(xml: &str, row_map: &RowTransformMap) -> String {
    if !row_map.has_shifts() {
        return xml.to_string();
    }
    let prefix = detect_xml_prefix(xml, "from")
        .or_else(|| detect_xml_prefix(xml, "to"))
        .map(|(p, _)| p)
        .unwrap_or("");
    let row_tag = qname(prefix, "row");
    let row_close = format!("</{row_tag}>");

    let rewrite_anchor_block = |input: &str, block_local: &str, use_end: bool| -> String {
        let block_tag = qname(prefix, block_local);
        let block_close = format!("</{block_tag}>");
        let mut out = String::with_capacity(input.len());
        let mut pos = 0;
        while let Some(start) = find_next_tag(input, pos, &block_tag) {
            let Some(open_end) = find_tag_end(input, start) else {
                break;
            };
            let Some(close_pos) = find_close_tag(input, open_end + 1, &block_close) else {
                break;
            };
            out.push_str(&input[pos..=open_end]);
            let inner = &input[open_end + 1..close_pos];
            if let Some(r_start) = find_next_tag(inner, 0, &row_tag) {
                if let (Some(r_open_end), Some(r_close_pos)) = (
                    find_tag_end(inner, r_start),
                    find_tag_end(inner, r_start)
                        .and_then(|oe| find_close_tag(inner, oe + 1, &row_close)),
                ) {
                    let body = inner[r_open_end + 1..r_close_pos].trim();
                    if let Ok(r0) = body.parse::<u32>() {
                        let mapped = if use_end {
                            row_map.map_end(r0.saturating_add(1))
                        } else {
                            row_map.map_start(r0.saturating_add(1))
                        };
                        if let Some(new_r1) = mapped {
                            out.push_str(&inner[..=r_open_end]);
                            out.push_str(&new_r1.saturating_sub(1).to_string());
                            out.push_str(&inner[r_close_pos..]);
                            out.push_str(&block_close);
                            pos = close_pos + block_close.len();
                            continue;
                        }
                    }
                }
            }
            out.push_str(inner);
            out.push_str(&block_close);
            pos = close_pos + block_close.len();
        }
        out.push_str(&input[pos..]);
        out
    };

    let updated = rewrite_anchor_block(xml, "from", false);
    rewrite_anchor_block(&updated, "to", true)
}

fn rewrite_chart_xml(xml: &str, all_sheet_maps: &HashMap<String, RowTransformMap>) -> String {
    if !all_sheet_maps.values().any(RowTransformMap::has_shifts) {
        return xml.to_string();
    }
    let Some((prefix, _)) = detect_xml_prefix(xml, "f") else {
        return xml.to_string();
    };
    let f_tag = qname(prefix, "f");
    let empty_map = RowTransformMap::new();
    rewrite_inner_formula_tags(xml, &f_tag, &empty_map, None, all_sheet_maps)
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

fn plan_worksheet_row_map(
    xml: &str,
    shared_strings: &[String],
    tables: &HashMap<String, Vec<HashMap<String, TemplateVal>>>,
) -> Result<RowTransformMap, String> {
    let Some((prefix, sd_open_start)) = detect_xml_prefix(xml, "sheetData") else {
        return Ok(RowTransformMap::new());
    };
    let Some(sd_open_end) = find_tag_end(xml, sd_open_start) else {
        return Ok(RowTransformMap::new());
    };
    let sd_open_tag = &xml[sd_open_start..=sd_open_end];
    if sd_open_tag.ends_with("/>") {
        return Ok(RowTransformMap::new());
    }
    let sd_body_start = sd_open_end + 1;
    let sd_close_tag = format!("</{}>", qname(prefix, "sheetData"));
    let Some(sd_body_end) = find_close_tag(xml, sd_body_start, &sd_close_tag) else {
        return Ok(RowTransformMap::new());
    };

    let body = &xml[sd_body_start..sd_body_end];
    let row_tag = qname(prefix, "row");
    let row_close_tag = format!("</{row_tag}>");
    let cell_tag = qname(prefix, "c");

    let mut row_map = RowTransformMap::new();
    let mut row_delta: i64 = 0;
    let mut fallback_row_num: u32 = 0;

    for row_xml in split_elements(body, &row_tag) {
        let Some(open_end) = find_tag_end(row_xml, 0) else {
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

        if open_tag.ends_with("/>") {
            let shifted = shift_row_num_checked(orig_row, row_delta)?;
            row_map.record_mapped(orig_row, shifted, shifted, row_delta);
            continue;
        }
        let inner_end =
            find_close_tag(row_xml, open_end + 1, &row_close_tag).unwrap_or(row_xml.len());
        let inner = &row_xml[open_end + 1..inner_end];
        let cells = split_elements(inner, &cell_tag);
        if let Some(tname) = detect_table_for_row(&cells, shared_strings, tables, prefix) {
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
                let extra = i64::try_from(items.len()).map_err(|_| {
                    "Template expansion exceeds Excel limit of 1,048,576 rows".to_string()
                })? - 1;
                row_delta += extra;
                row_map.record_mapped(orig_row, first_new, last_new, row_delta);
            }
        } else {
            let cur_row = shift_row_num_checked(orig_row, row_delta)?;
            row_map.record_mapped(orig_row, cur_row, cur_row, row_delta);
        }
    }
    Ok(row_map)
}

fn transform_worksheet_xml(
    xml: &str,
    shared_strings: &[String],
    scalars: &HashMap<String, TemplateVal>,
    tables: &HashMap<String, Vec<HashMap<String, TemplateVal>>>,
    current_sheet_lower: Option<&str>,
    all_sheet_maps: &HashMap<String, RowTransformMap>,
    escape_formulas: bool,
) -> Result<(String, RowTransformMap), String> {
    let Some((prefix, sd_open_start)) = detect_xml_prefix(xml, "sheetData") else {
        return Ok((xml.to_string(), RowTransformMap::new()));
    };
    let Some(sd_open_end) = find_tag_end(xml, sd_open_start) else {
        return Ok((xml.to_string(), RowTransformMap::new()));
    };
    let sd_open_tag = &xml[sd_open_start..=sd_open_end];
    if sd_open_tag.ends_with("/>") {
        return Ok((xml.to_string(), RowTransformMap::new()));
    }
    let sd_body_start = sd_open_end + 1;
    let sd_close_tag = format!("</{}>", qname(prefix, "sheetData"));
    let Some(sd_body_end) = find_close_tag(xml, sd_body_start, &sd_close_tag) else {
        return Ok((xml.to_string(), RowTransformMap::new()));
    };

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
    let mut has_table_rows = false;
    let mut planned: Vec<PlannedRow<'_>> = Vec::with_capacity(rows.len());
    let mut shared_masters: HashMap<String, (u32, usize, String)> = HashMap::new();

    for row_xml in rows {
        let Some(open_end) = find_tag_end(row_xml, 0) else {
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
            let shifted = shift_row_num_checked(orig_row, row_delta)?;
            row_map.record_mapped(orig_row, shifted, shifted, row_delta);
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
            let cur_row = shift_row_num_checked(orig_row, row_delta)?;
            row_map.record_mapped(orig_row, cur_row, cur_row, row_delta);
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
                        has_table_rows,
                        current_sheet_lower,
                        all_sheet_maps,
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
                    has_table_rows,
                    current_sheet_lower,
                    all_sheet_maps,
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
    new_tail = rewrite_auto_filter(&new_tail, &row_map, prefix);
    new_tail = rewrite_conditional_formattings(
        &new_tail,
        &row_map,
        current_sheet_lower,
        all_sheet_maps,
        prefix,
    );
    new_tail = rewrite_data_validations(
        &new_tail,
        &row_map,
        current_sheet_lower,
        all_sheet_maps,
        prefix,
    );
    new_tail = rewrite_hyperlinks(
        &new_tail,
        &row_map,
        current_sheet_lower,
        all_sheet_maps,
        prefix,
    );
    new_tail = rewrite_row_breaks(&new_tail, &row_map, prefix);
    new_tail = rewrite_x14_extensions(&new_tail, &row_map, current_sheet_lower, all_sheet_maps);

    let mut out = String::with_capacity(new_head.len() + new_body.len() + new_tail.len() + 32);
    out.push_str(&new_head);
    out.push_str(sd_open_tag);
    out.push_str(&new_body);
    out.push_str(&sd_close_tag);
    out.push_str(&new_tail);
    Ok((out, row_map))
}

fn shift_row_num_checked(orig: u32, delta: i64) -> Result<u32, String> {
    let shifted = i64::from(orig) + delta;
    if shifted > 1_048_576 {
        return Err("Template expansion exceeds Excel limit of 1,048,576 rows".to_string());
    }
    if shifted <= 1 {
        Ok(1)
    } else {
        u32::try_from(shifted)
            .map_err(|_| "Template expansion exceeds Excel limit of 1,048,576 rows".to_string())
    }
}

fn shift_row_num(orig: u32, delta: i64) -> u32 {
    let shifted = i64::from(orig) + delta;
    if shifted <= 1 {
        1
    } else {
        u32::try_from(shifted).unwrap_or(1_048_576).min(1_048_576)
    }
}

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
    if let Some(&(idx, ref raw_name)) = entry_index_by_norm.get("_rels/.rels") {
        let entry = archive
            .by_index(idx)
            .map_err(|e| format!("Failed reading zip entry {idx}: {e}"))?;
        let root_rels_xml = read_entry_string_limited(entry, raw_name, &mut total_read)?;
        for rel in parse_relationships(&root_rels_xml, "") {
            if !rel.external && rel.rel_type.ends_with("/officeDocument") {
                workbook_norm = rel.target;
                break;
            }
        }
    }

    let wb_dir = parent_dir_of(&workbook_norm).to_string();
    let wb_rels_norm = rels_path_for(&workbook_norm);

    let workbook_xml_orig =
        if let Some(&(idx, ref raw_name)) = entry_index_by_norm.get(&workbook_norm) {
            let entry = archive
                .by_index(idx)
                .map_err(|e| format!("Failed reading zip entry {idx}: {e}"))?;
            Some(read_entry_string_limited(entry, raw_name, &mut total_read)?)
        } else {
            None
        };

    let rels_xml_orig = if let Some(&(idx, ref raw_name)) = entry_index_by_norm.get(&wb_rels_norm) {
        let entry = archive
            .by_index(idx)
            .map_err(|e| format!("Failed reading zip entry {idx}: {e}"))?;
        Some(read_entry_string_limited(entry, raw_name, &mut total_read)?)
    } else {
        None
    };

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

    let shared_strings =
        if let Some(&(idx, ref raw_name)) = entry_index_by_norm.get(&shared_strings_norm) {
            let entry = archive
                .by_index(idx)
                .map_err(|e| format!("Failed reading zip entry {idx}: {e}"))?;
            let ss_xml = read_entry_string_limited(entry, raw_name, &mut total_read)?;
            parse_shared_strings(&ss_xml)
        } else {
            Vec::new()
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
    let mut sheet_row_maps_by_name: HashMap<String, RowTransformMap> = HashMap::new();
    for (idx, raw_name, norm) in worksheet_indices {
        let entry = archive
            .by_index(idx)
            .map_err(|e| format!("Failed reading zip entry {idx}: {e}"))?;
        let sheet_xml = read_entry_string_limited(entry, &raw_name, &mut total_read)?;
        let planned_map = plan_worksheet_row_map(&sheet_xml, &shared_strings, tables)?;
        if let Some(name_lower) = sheet_name_by_norm.get(&norm) {
            sheet_row_maps_by_name.insert(name_lower.clone(), planned_map);
        }
        raw_sheets.push((norm, sheet_xml));
    }

    let mut transformed_parts: HashMap<String, String> = HashMap::new();
    let mut removed_parts: HashSet<String> = HashSet::new();
    let mut sheet_row_maps_by_path: HashMap<String, RowTransformMap> = HashMap::new();
    for (norm, sheet_xml) in &raw_sheets {
        let cur_name_lower = sheet_name_by_norm.get(norm).map(String::as_str);
        let (transformed, row_map) = transform_worksheet_xml(
            sheet_xml,
            &shared_strings,
            scalars,
            tables,
            cur_name_lower,
            &sheet_row_maps_by_name,
            escape_formulas,
        )?;
        transformed_parts.insert(norm.clone(), transformed);
        sheet_row_maps_by_path.insert(norm.clone(), row_map);
    }

    let mut chart_norms: HashSet<String> = HashSet::new();
    for (sheet_norm, row_map) in &sheet_row_maps_by_path {
        let ws_rels_norm = rels_path_for(sheet_norm);
        let Some(&(rels_idx, ref rels_raw)) = entry_index_by_norm.get(&ws_rels_norm) else {
            continue;
        };
        let entry = archive
            .by_index(rels_idx)
            .map_err(|e| format!("Failed reading zip entry {rels_idx}: {e}"))?;
        let mut ws_rels_xml = read_entry_string_limited(entry, rels_raw, &mut total_read)?;
        let mut ws_rels_modified = false;
        let ws_dir = parent_dir_of(sheet_norm);
        for rel in parse_relationships(&ws_rels_xml, ws_dir) {
            if rel.external {
                continue;
            }
            if rel.rel_type.ends_with("/drawing") {
                if row_map.has_shifts() {
                    if let Some(&(d_idx, ref d_raw)) = entry_index_by_norm.get(&rel.target) {
                        let d_entry = archive
                            .by_index(d_idx)
                            .map_err(|e| format!("Failed reading zip entry {d_idx}: {e}"))?;
                        let d_xml = read_entry_string_limited(d_entry, d_raw, &mut total_read)?;
                        transformed_parts
                            .insert(rel.target.clone(), rewrite_drawing_xml(&d_xml, row_map));
                    }
                }
                let draw_rels_norm = rels_path_for(&rel.target);
                if let Some(&(dr_idx, ref dr_raw)) = entry_index_by_norm.get(&draw_rels_norm) {
                    let dr_entry = archive
                        .by_index(dr_idx)
                        .map_err(|e| format!("Failed reading zip entry {dr_idx}: {e}"))?;
                    let dr_xml = read_entry_string_limited(dr_entry, dr_raw, &mut total_read)?;
                    let draw_dir = parent_dir_of(&rel.target);
                    for drel in parse_relationships(&dr_xml, draw_dir) {
                        if !drel.external && drel.rel_type.ends_with("/chart") {
                            chart_norms.insert(drel.target);
                        }
                    }
                }
            } else if row_map.has_shifts() {
                if rel.rel_type.ends_with("/table") {
                    if let Some(&(t_idx, ref t_raw)) = entry_index_by_norm.get(&rel.target) {
                        let t_entry = archive
                            .by_index(t_idx)
                            .map_err(|e| format!("Failed reading zip entry {t_idx}: {e}"))?;
                        let t_xml = read_entry_string_limited(t_entry, t_raw, &mut total_read)?;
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
                            ws_rels_xml = strip_xml_element_containing(
                                &ws_rels_xml,
                                &rel_tag,
                                &format!("Id=\"{}\"", rel.id),
                            );
                            ws_rels_modified = true;
                        }
                    }
                } else if rel.rel_type.ends_with("/comments") {
                    if let Some(&(c_idx, ref c_raw)) = entry_index_by_norm.get(&rel.target) {
                        let c_entry = archive
                            .by_index(c_idx)
                            .map_err(|e| format!("Failed reading zip entry {c_idx}: {e}"))?;
                        let c_xml = read_entry_string_limited(c_entry, c_raw, &mut total_read)?;
                        transformed_parts.insert(
                            rel.target.clone(),
                            rewrite_comments_xml(&c_xml, row_map, "comment"),
                        );
                    }
                } else if rel.rel_type.ends_with("/threadedComment") {
                    if let Some(&(c_idx, ref c_raw)) = entry_index_by_norm.get(&rel.target) {
                        let c_entry = archive
                            .by_index(c_idx)
                            .map_err(|e| format!("Failed reading zip entry {c_idx}: {e}"))?;
                        let c_xml = read_entry_string_limited(c_entry, c_raw, &mut total_read)?;
                        transformed_parts.insert(
                            rel.target.clone(),
                            rewrite_comments_xml(&c_xml, row_map, "threadedComment"),
                        );
                    }
                } else if rel.rel_type.ends_with("/vmlDrawing") {
                    if let Some(&(v_idx, ref v_raw)) = entry_index_by_norm.get(&rel.target) {
                        let v_entry = archive
                            .by_index(v_idx)
                            .map_err(|e| format!("Failed reading zip entry {v_idx}: {e}"))?;
                        let v_xml = read_entry_string_limited(v_entry, v_raw, &mut total_read)?;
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

    if sheet_row_maps_by_name
        .values()
        .any(RowTransformMap::has_shifts)
    {
        for chart_norm in chart_norms {
            if let Some(&(ch_idx, ref ch_raw)) = entry_index_by_norm.get(&chart_norm) {
                let ch_entry = archive
                    .by_index(ch_idx)
                    .map_err(|e| format!("Failed reading zip entry {ch_idx}: {e}"))?;
                let ch_xml = read_entry_string_limited(ch_entry, ch_raw, &mut total_read)?;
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
                writer
                    .start_file(&name, options)
                    .map_err(|e| format!("Failed starting {name}: {e}"))?;
                writer
                    .write_all(cleaned.as_bytes())
                    .map_err(|e| format!("Failed writing {name}: {e}"))?;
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
                writer
                    .start_file(&name, options)
                    .map_err(|e| format!("Failed starting {name}: {e}"))?;
                writer
                    .write_all(cleaned.as_bytes())
                    .map_err(|e| format!("Failed writing {name}: {e}"))?;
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
                writer
                    .start_file(&name, options)
                    .map_err(|e| format!("Failed starting {name}: {e}"))?;
                writer
                    .write_all(rewritten.as_bytes())
                    .map_err(|e| format!("Failed writing {name}: {e}"))?;
                continue;
            }

            if let Some(transformed) = transformed_parts.get(&norm) {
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
