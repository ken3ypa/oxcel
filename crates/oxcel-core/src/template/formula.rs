use std::collections::{HashMap, HashSet};

use super::xml::{
    extract_attr, find_close_tag, find_next_tag, find_tag_end, has_child_tag, qname, remove_attr,
    replace_attr_value, unwrap_cdata, xml_escape_text,
};

#[derive(Clone, Debug, Default)]
pub struct RowTransformMap {
    pub(super) mapped: HashMap<u32, (u32, u32)>,
    pub(super) deleted: HashSet<u32>,
    deltas: Vec<(u32, i64)>,
    has_shifts_flag: bool,
}

impl RowTransformMap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record_mapped(&mut self, orig: u32, first: u32, last: u32, row_delta: i64) {
        if first != orig || last != orig {
            self.has_shifts_flag = true;
        }
        self.mapped.insert(orig, (first, last));
        self.record_delta(orig, row_delta);
    }

    pub fn record_deleted(&mut self, orig: u32, row_delta: i64) {
        self.has_shifts_flag = true;
        self.deleted.insert(orig);
        self.record_delta(orig, row_delta);
    }

    fn record_delta(&mut self, orig: u32, row_delta: i64) {
        if self.deltas.last().map(|&(_, d)| d) != Some(row_delta) {
            self.deltas.push((orig, row_delta));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.mapped.is_empty() && self.deleted.is_empty()
    }

    pub fn has_shifts(&self) -> bool {
        self.has_shifts_flag
    }

    pub fn delta_before(&self, r: u32) -> i64 {
        let idx = self.deltas.partition_point(|&(orig, _)| orig < r);
        if idx == 0 {
            0
        } else {
            self.deltas[idx - 1].1
        }
    }

    pub fn map_start(&self, r: u32) -> Option<u32> {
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

    pub fn map_end(&self, r: u32) -> Option<u32> {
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

pub fn shift_row_num_checked(orig: u32, delta: i64) -> Result<u32, String> {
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

pub fn shift_row_num(orig: u32, delta: i64) -> u32 {
    let shifted = i64::from(orig) + delta;
    if shifted <= 1 {
        1
    } else {
        u32::try_from(shifted).unwrap_or(1_048_576).min(1_048_576)
    }
}

pub fn col_index_to_letters(index: usize) -> String {
    let mut n = index + 1;
    let mut chars = Vec::new();
    while n > 0 {
        let rem = u8::try_from((n - 1) % 26).unwrap_or(0);
        chars.push((b'A' + rem) as char);
        n = (n - 1) / 26;
    }
    chars.into_iter().rev().collect()
}

pub fn col_letters_to_index(col: &str) -> usize {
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

pub fn split_cell_ref(cell_ref: &str) -> Option<(&str, u32)> {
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

pub fn shift_a1_range(range_str: &str, row_map: &RowTransformMap) -> Option<String> {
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

pub(super) fn shift_space_separated_ranges(
    raw_ranges: &str,
    row_map: &RowTransformMap,
) -> Option<String> {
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

pub(super) fn split_outside_single_quotes(input: &str, delim: char) -> Vec<&str> {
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

impl PendingSheet {
    fn resolve<'a>(
        &self,
        row_map: &'a RowTransformMap,
        current_sheet_lower: Option<&str>,
        all_sheet_maps: Option<&'a HashMap<String, &'a RowTransformMap>>,
        repeating: Option<(u32, u32, u32)>,
    ) -> Option<ResolvedSheetRef<'a>> {
        match self {
            PendingSheet::Current => Some((row_map, repeating)),
            PendingSheet::Skip => None,
            PendingSheet::Target(target_lower) => {
                if current_sheet_lower == Some(target_lower.as_str()) {
                    Some((row_map, repeating))
                } else {
                    all_sheet_maps
                        .and_then(|m| m.get(target_lower.as_str()).copied())
                        .map(|m| (m, None))
                }
            }
        }
    }
}

fn map_row_range(
    t_map: &RowTransformMap,
    t_rep: Option<(u32, u32, u32)>,
    r1: u32,
    ra1: bool,
    r2: u32,
    ra2: bool,
) -> Option<(u32, u32)> {
    let swapped = r1 > r2;
    let (lo, hi) = if swapped { (r2, r1) } else { (r1, r2) };
    let (mapped_lo, mapped_hi) = if let Some((orig_row, first_new, cur_row)) = t_rep {
        let (lo_abs, hi_abs) = if swapped { (ra2, ra1) } else { (ra1, ra2) };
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
    let (new_lo, new_hi) = (mapped_lo?, mapped_hi?);
    if new_hi < new_lo {
        return None;
    }
    Some(if swapped {
        (new_hi, new_lo)
    } else {
        (new_lo, new_hi)
    })
}

pub fn rewrite_formula_refs(
    formula: &str,
    row_map: &RowTransformMap,
    current_sheet_lower: Option<&str>,
    all_sheet_maps: Option<&HashMap<String, &RowTransformMap>>,
    repeating: Option<(u32, u32, u32)>,
) -> String {
    let any_sheet_shifts = row_map.has_shifts()
        || all_sheet_maps.is_some_and(|m| m.values().any(|rm| rm.has_shifts()));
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
                if unquoted.contains(':')
                    || unquoted.contains('[')
                    || (start > 0 && bytes[start - 1] == b']')
                {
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
                    let resolved =
                        pending.resolve(row_map, current_sheet_lower, all_sheet_maps, repeating);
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
                            if let Some((out_r1, out_r2)) =
                                map_row_range(t_map, t_rep, r1, ra1, r2, ra2)
                            {
                                out.push_str(&format_dollar_cell(ca1, c1, ra1, out_r1));
                                out.push(':');
                                out.push_str(rhs_prefix);
                                out.push_str(&format_dollar_cell(ca2, c2, ra2, out_r2));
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
                    let resolved =
                        pending.resolve(row_map, current_sheet_lower, all_sheet_maps, repeating);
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
                    if let Some((or1, or2)) = map_row_range(t_map, t_rep, r1, ra1, r2, ra2) {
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

pub(super) struct FormulaCellCtx<'a> {
    pub(super) cell_col: &'a str,
    pub(super) orig_row: u32,
    pub(super) new_row: u32,
    pub(super) is_repeating: bool,
}

pub(super) fn rewrite_formula_tag_body(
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

pub(super) fn strip_formula_cached_value(inner_xml: &str, prefix: &str) -> String {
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

pub(super) fn extract_shared_formula_master(
    cell_xml: &str,
    prefix: &str,
) -> Option<(String, String)> {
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

pub(super) fn materialize_shared_follower(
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

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    #[kani::proof]
    #[kani::unwind(8)]
    fn kani_col_index_letters_bijection() {
        let idx: usize = kani::any();
        kani::assume(idx < 16_384);
        let letters = col_index_to_letters(idx);
        assert!(!letters.is_empty());
        assert_eq!(col_letters_to_index(&letters), idx);
    }

    #[kani::proof]
    #[kani::unwind(12)]
    fn kani_split_cell_ref_roundtrip() {
        let col_idx: usize = kani::any();
        let row: u32 = kani::any();
        kani::assume(col_idx < 702);
        kani::assume((1..=1_048_576).contains(&row));
        let col = col_index_to_letters(col_idx);
        let cell_ref = format!("{col}{row}");
        let parsed = split_cell_ref(&cell_ref);
        assert_eq!(parsed, Some((col.as_str(), row)));
    }

    #[kani::proof]
    fn kani_shift_row_num_checked_bounds() {
        let orig: u32 = kani::any();
        let delta: i64 = kani::any();
        kani::assume((1..=1_048_576).contains(&orig));
        kani::assume((-1_048_576..=1_048_576).contains(&delta));
        match shift_row_num_checked(orig, delta) {
            Ok(shifted) => {
                assert!((1..=1_048_576).contains(&shifted));
            }
            Err(_) => {
                assert!(i64::from(orig) + delta > 1_048_576);
            }
        }
    }

    #[kani::proof]
    #[kani::unwind(8)]
    fn kani_row_transform_map_monotonicity() {
        let counts: [u32; 4] = [kani::any(), kani::any(), kani::any(), kani::any()];
        for c in counts {
            kani::assume(c <= 3);
        }

        let mut map = RowTransformMap::new();
        let mut cur_new: u32 = 1;
        let mut delta: i64 = 0;

        for (i, &count) in counts.iter().enumerate() {
            let orig = (i as u32) + 1;
            if count == 0 {
                delta -= 1;
                map.record_deleted(orig, delta);
            } else {
                let first = cur_new;
                let last = cur_new + count - 1;
                delta += i64::from(count) - 1;
                map.record_mapped(orig, first, last, delta);
                cur_new += count;
            }
        }

        let r1: u32 = kani::any();
        let r2: u32 = kani::any();
        kani::assume((1..=6).contains(&r1));
        kani::assume((1..=6).contains(&r2));
        kani::assume(r1 < r2);

        if let (Some(s1), Some(s2)) = (map.map_start(r1), map.map_start(r2)) {
            assert!(s1 <= s2);
            assert!((1..=1_048_576).contains(&s1));
            assert!((1..=1_048_576).contains(&s2));
        }
        if let (Some(e1), Some(e2)) = (map.map_end(r1), map.map_end(r2)) {
            assert!(e1 <= e2);
        }
    }

    #[kani::proof]
    #[kani::unwind(8)]
    fn kani_deleted_row_becomes_ref_error_and_absolute_pinned() {
        let mut map = RowTransformMap::new();
        map.record_mapped(1, 1, 1, 0);
        map.record_deleted(2, -1);
        map.record_mapped(3, 2, 2, -1);

        let rewritten_del = rewrite_formula_refs("SUM(B2:B2)+$A$1", &map, None, None, None);
        assert_eq!(rewritten_del, "SUM(#REF!)+$A$1");

        let range_del = shift_a1_range("A2:C2", &map);
        assert!(range_del.is_none());
    }
}
