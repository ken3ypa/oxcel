pub(super) fn find_tag_end(xml: &str, start: usize) -> Option<usize> {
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

fn skip_xml_non_tag(xml: &str, lt: usize, skip_pi: bool) -> Option<Option<usize>> {
    let rest = &xml[lt..];
    if rest.starts_with("<!--") {
        return Some(rest.find("-->").map(|end| lt + end + 3));
    }
    if rest.starts_with("<![CDATA[") {
        return Some(rest.find("]]>").map(|end| lt + end + 3));
    }
    if skip_pi && rest.starts_with("<?") {
        return Some(rest.find("?>").map(|end| lt + end + 2));
    }
    None
}

pub(super) fn find_next_tag(xml: &str, from: usize, tag_name: &str) -> Option<usize> {
    let open_prefix = format!("<{tag_name}");
    let bytes = xml.as_bytes();
    let mut pos = from;
    while pos < bytes.len() {
        let rel = xml[pos..].find('<')?;
        let lt = pos + rel;
        if let Some(next_pos) = skip_xml_non_tag(xml, lt, true) {
            pos = next_pos?;
            continue;
        }
        if xml[lt..].starts_with(&open_prefix) {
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

pub(super) fn find_close_tag(xml: &str, from: usize, close_tag: &str) -> Option<usize> {
    let bytes = xml.as_bytes();
    let mut pos = from;
    while pos < bytes.len() {
        let rel = xml[pos..].find('<')?;
        let lt = pos + rel;
        if let Some(next_pos) = skip_xml_non_tag(xml, lt, false) {
            pos = next_pos?;
            continue;
        }
        if xml[lt..].starts_with(close_tag) {
            return Some(lt);
        }
        let end = find_tag_end(xml, lt + 1)?;
        pos = end + 1;
    }
    None
}

pub(super) fn detect_xml_prefix<'a>(xml: &'a str, local_name: &str) -> Option<(&'a str, usize)> {
    let bytes = xml.as_bytes();
    let mut pos = 0;
    while let Some(rel) = xml[pos..].find('<') {
        let lt = pos + rel;
        if let Some(next_pos) = skip_xml_non_tag(xml, lt, true) {
            pos = next_pos?;
            continue;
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

pub(super) fn qname(prefix: &str, local: &str) -> String {
    if prefix.is_empty() {
        local.to_string()
    } else {
        format!("{prefix}{local}")
    }
}

pub(super) fn unwrap_cdata(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(inner) = trimmed
        .strip_prefix("<![CDATA[")
        .and_then(|s| s.strip_suffix("]]>"))
    {
        return inner.to_string();
    }
    xml_unescape(raw)
}

fn is_valid_xml_char(ch: char) -> bool {
    let cp = ch as u32;
    matches!(cp, 0x09 | 0x0A | 0x0D | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF)
}

pub(super) fn strip_invalid_xml_chars(input: &str) -> String {
    input.chars().filter(|&ch| is_valid_xml_char(ch)).collect()
}

pub(super) fn xml_escape(input: &str) -> String {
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

pub(super) fn xml_escape_text(input: &str) -> String {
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

pub(crate) fn xml_unescape(input: &str) -> String {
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

fn find_attr_span_matching(
    tag: &str,
    mut pred: impl FnMut(&str) -> bool,
) -> Option<(usize, usize, usize)> {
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
        if pred(&tag[name_start..name_end]) {
            return Some((name_start, val_start, val_end));
        }
        i = val_end + 1;
    }
    None
}

pub(super) fn find_attr_span(tag: &str, attr_name: &str) -> Option<(usize, usize, usize)> {
    find_attr_span_matching(tag, |name| name == attr_name)
}

pub(super) fn extract_attr<'a>(tag: &'a str, attr_name: &str) -> Option<&'a str> {
    let (_, val_start, val_end) = find_attr_span(tag, attr_name)?;
    Some(&tag[val_start..val_end])
}

pub(super) fn extract_prefixed_attr<'a>(tag: &'a str, local_name: &str) -> Option<&'a str> {
    let (_, val_start, val_end) = find_attr_span_matching(tag, |full| {
        full.split_once(':')
            .is_some_and(|(prefix, local)| !prefix.is_empty() && local == local_name)
    })?;
    Some(&tag[val_start..val_end])
}

pub(super) fn replace_attr_value(tag: &str, attr_name: &str, new_val: &str) -> String {
    if let Some((_, val_start, val_end)) = find_attr_span(tag, attr_name) {
        let mut out = String::with_capacity(tag.len() + new_val.len());
        out.push_str(&tag[..val_start]);
        out.push_str(new_val);
        out.push_str(&tag[val_end..]);
        return out;
    }
    tag.to_string()
}

pub(super) fn upsert_attr(tag: &str, attr_name: &str, new_val: &str) -> String {
    if find_attr_span(tag, attr_name).is_some() {
        return replace_attr_value(tag, attr_name, new_val);
    }
    if let Some(prefix) = tag.strip_suffix("/>") {
        format!("{prefix} {attr_name}=\"{new_val}\"/>")
    } else if let Some(prefix) = tag.strip_suffix('>') {
        format!("{prefix} {attr_name}=\"{new_val}\">")
    } else {
        tag.to_string()
    }
}

pub(super) fn remove_attr(tag: &str, attr_name: &str) -> String {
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

pub(super) fn has_child_tag(xml: &str, tag_name: &str) -> bool {
    find_next_tag(xml, 0, tag_name).is_some()
}

pub(super) fn extract_tag_inner<'a>(
    xml: &'a str,
    open_tag: &str,
    close_tag: &str,
) -> Option<&'a str> {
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

pub(super) fn split_elements<'a>(body: &'a str, tag_name: &str) -> Vec<&'a str> {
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

pub(super) fn rewrite_tag_elements(
    xml: &str,
    tag_name: &str,
    mut f: impl FnMut(&str, Option<&str>) -> Option<String>,
) -> String {
    let close_tag = format!("</{tag_name}>");
    let mut out = String::with_capacity(xml.len() + 32);
    let mut pos = 0;
    while let Some(start) = find_next_tag(xml, pos, tag_name) {
        let Some(open_end) = find_tag_end(xml, start) else {
            break;
        };
        let open_tag = &xml[start..=open_end];
        let (elem_end, body_opt) = if open_tag.ends_with("/>") {
            (open_end + 1, None)
        } else if let Some(close_pos) = find_close_tag(xml, open_end + 1, &close_tag) {
            (
                close_pos + close_tag.len(),
                Some(&xml[open_end + 1..close_pos]),
            )
        } else {
            out.push_str(&xml[pos..]);
            return out;
        };
        out.push_str(&xml[pos..start]);
        if let Some(replacement) = f(open_tag, body_opt) {
            out.push_str(&replacement);
        }
        pos = elem_end;
    }
    out.push_str(&xml[pos..]);
    out
}

pub(super) fn rewrite_tag_body(
    xml: &str,
    tag_name: &str,
    mut f: impl FnMut(&str) -> Option<String>,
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
        let body = &xml[body_start..close_pos];
        out.push_str(open_tag);
        if let Some(new_body) = f(body) {
            out.push_str(&new_body);
        } else {
            out.push_str(body);
        }
        out.push_str(&close_tag);
        pos = close_pos + close_tag.len();
    }
    out.push_str(&xml[pos..]);
    out
}

pub(super) fn rewrite_container_children(
    xml: &str,
    container_tag: &str,
    item_tag: &str,
    mut map_item: impl FnMut(&str, &mut Vec<String>),
    update_open: impl FnOnce(&str, &[String]) -> String,
) -> String {
    let close_tag = format!("</{container_tag}>");
    let Some(start) = find_next_tag(xml, 0, container_tag) else {
        return xml.to_string();
    };
    let Some(open_end) = find_tag_end(xml, start) else {
        return xml.to_string();
    };
    let container_open = &xml[start..=open_end];
    if container_open.ends_with("/>") {
        return xml.to_string();
    }
    let Some(close_pos) = find_close_tag(xml, open_end + 1, &close_tag) else {
        return xml.to_string();
    };
    let container_body = &xml[open_end + 1..close_pos];
    let mut kept = Vec::new();
    for elem in split_elements(container_body, item_tag) {
        map_item(elem, &mut kept);
    }
    let mut out = String::with_capacity(xml.len() + 32);
    out.push_str(&xml[..start]);
    if !kept.is_empty() {
        out.push_str(&update_open(container_open, &kept));
        for item in &kept {
            out.push_str(item);
        }
        out.push_str(&close_tag);
    }
    out.push_str(&xml[close_pos + close_tag.len()..]);
    out
}

pub(super) fn strip_xml_element_containing(xml: &str, tag_name: &str, needle: &str) -> String {
    let close_tag = format!("</{tag_name}>");
    let needle_lower = needle.to_ascii_lowercase();
    rewrite_tag_elements(xml, tag_name, |open_tag, body_opt| {
        let matched = open_tag.to_ascii_lowercase().contains(&needle_lower)
            || body_opt.is_some_and(|b| b.to_ascii_lowercase().contains(&needle_lower));
        if matched {
            None
        } else {
            Some(match body_opt {
                Some(body) => format!("{open_tag}{body}{close_tag}"),
                None => open_tag.to_string(),
            })
        }
    })
}
