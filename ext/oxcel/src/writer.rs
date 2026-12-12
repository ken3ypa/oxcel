use std::borrow::Cow;
use std::cell::RefCell;

use magnus::{
    prelude::*, r_hash::ForEach, Error, Float, Integer, RArray, RHash, RString, Ruby, Value,
};
use oxcel_core::value::{
    escape_formula_str, is_safe_excel_i64, needs_formula_escape, normalize_excel_string_checked,
    utf16_truncate_byte_len, ExcelStringPolicy, LargeIntegerPolicy, TruncatePolicy,
    MAX_EXCEL_STRING_UTF16_UNITS, MAX_SAFE_EXCEL_INTEGER,
};
use rust_xlsxwriter::{
    DataValidation, ExcelDateTime as WriteDateTime, Format, Formula, Note, Url, Workbook,
};

use crate::error::{
    closed_err, data_loss_err, emit_warning, file_err, oxcel_err, parse_large_integer_policy,
    parse_truncate_policy,
};
use crate::format::{build_format, parse_color};
use crate::gvl::{check_ints, without_gvl};
use crate::rich::{
    add_conditional_format as apply_conditional_format, add_table as apply_table,
    cjk_display_width, insert_chart as apply_chart, insert_image as apply_image,
};

const EXCEL_MAX_COL: usize = 16_383;
const EXCEL_MAX_ROW: u32 = 1_048_575;

fn strip_url_scheme_for_display(url: &str) -> Cow<'_, str> {
    if url.len() >= 7 && url[..7].eq_ignore_ascii_case("mailto:") {
        return Cow::Borrowed(&url[7..]);
    }
    if url.len() >= 9 && url[..9].eq_ignore_ascii_case("internal:") {
        return Cow::Borrowed(&url[9..]);
    }
    if url.len() >= 7 && url[..7].eq_ignore_ascii_case("file://") {
        let step1 = if url.len() >= 8 && url[..8].eq_ignore_ascii_case("file:///") {
            &url[8..]
        } else {
            url
        };
        let step2 = if step1.len() >= 7 && step1[..7].eq_ignore_ascii_case("file://") {
            &step1[7..]
        } else {
            step1
        };
        return Cow::Borrowed(step2);
    }
    Cow::Borrowed(url)
}

struct SheetMeta {
    col_widths: Vec<f64>,
    constant_memory: bool,
    row_count: u32,
    flushed_before_row: Option<u32>,
}

impl SheetMeta {
    fn new(constant_memory: bool) -> Self {
        Self {
            col_widths: Vec::new(),
            constant_memory,
            row_count: 0,
            flushed_before_row: None,
        }
    }

    fn check_row(&self, ruby: &Ruby, target_row: u32, op: &str) -> Result<(), Error> {
        if self.constant_memory {
            if let Some(cur) = self.flushed_before_row {
                if target_row < cur {
                    return Err(oxcel_err(
                        ruby,
                        format!(
                            "cannot {op} on previously flushed row {target_row} in constant_memory mode (current row is {cur})"
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    fn record_width(&mut self, col: u16, width: f64) {
        let idx = usize::from(col);
        if idx >= self.col_widths.len() {
            self.col_widths.resize(idx + 1, 0.0);
        }
        if width > self.col_widths[idx] {
            self.col_widths[idx] = width;
        }
    }

    fn record_row_write(&mut self, row: u32) {
        self.flushed_before_row = Some(self.flushed_before_row.map_or(row, |m| m.max(row)));
        let next_count = row.saturating_add(1);
        if next_count > self.row_count {
            self.row_count = next_count;
        }
    }

    fn record_logical_row_end(&mut self, last_row: u32) {
        let next_count = last_row.saturating_add(1);
        if next_count > self.row_count {
            self.row_count = next_count;
        }
    }
}

struct WriterState {
    workbook: Option<Workbook>,
    workbook_id: u64,
    formats: Vec<(Format, bool)>,
    sheets: Vec<SheetMeta>,
    default_date_format: Format,
    default_datetime_format: Format,
    default_date_fmt_str: String,
    default_datetime_fmt_str: String,
    default_plain_format: Format,
    escape_formulas: bool,
    large_integers: LargeIntegerPolicy,
    on_truncate: TruncatePolicy,
}

fn lookup_format<'a>(
    ruby: &Ruby,
    formats: &'a [(Format, bool)],
    id: usize,
) -> Result<(&'a Format, bool), Error> {
    formats
        .get(id)
        .map(|(f, has_nf)| (f, *has_nf))
        .ok_or_else(|| {
            Error::new(
                ruby.exception_arg_error(),
                format!("invalid format_id: {id}"),
            )
        })
}

fn validate_row_index(ruby: &Ruby, row: u32) -> Result<(), Error> {
    if row > EXCEL_MAX_ROW {
        return Err(Error::new(
            ruby.exception_arg_error(),
            format!("row index {row} exceeds Excel maximum ({EXCEL_MAX_ROW})"),
        ));
    }
    Ok(())
}

fn extract_excel_ymd(ruby: &Ruby, val: Value) -> Result<(u16, u8, u8), Error> {
    let raw_y: i32 = val.funcall("year", ())?;
    if !(1900..=9999).contains(&raw_y) {
        return Err(Error::new(
            ruby.exception_arg_error(),
            format!("Excel dates must have year in 1900..=9999, got {raw_y}"),
        ));
    }
    let y = u16::try_from(raw_y).map_err(|_| {
        Error::new(
            ruby.exception_arg_error(),
            format!("Excel dates must have year in 1900..=9999, got {raw_y}"),
        )
    })?;
    let m: u8 = val.funcall("month", ())?;
    let d: u8 = val.funcall("day", ())?;
    Ok((y, m, d))
}

fn resolve_temporal_format<'a>(
    fmt: Option<(&'a Format, bool)>,
    default_fmt: &'a Format,
    default_fmt_str: &str,
) -> Cow<'a, Format> {
    match fmt {
        Some((f, true)) => Cow::Borrowed(f),
        Some((f, false)) => Cow::Owned(f.clone().set_num_format(default_fmt_str)),
        None => Cow::Borrowed(default_fmt),
    }
}

fn apply_col_widths(
    ruby: &Ruby,
    ws: &mut rust_xlsxwriter::Worksheet,
    widths: &[f64],
    padding: f64,
    min_w: f64,
    max_w: f64,
) -> Result<(), Error> {
    for (idx, &raw_w) in widths.iter().enumerate() {
        if raw_w <= 0.0 {
            continue;
        }
        let Ok(col) = u16::try_from(idx) else {
            break;
        };
        let target = (raw_w + padding).clamp(min_w, max_w);
        ws.set_column_width(col, target)
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
    }
    Ok(())
}

#[magnus::wrap(class = "Oxcel::NativeWriter", free_immediately, size)]
pub struct NativeWriter {
    state: RefCell<WriterState>,
}

struct WriteCtx<'a> {
    ruby: &'a Ruby,
    ws: &'a mut rust_xlsxwriter::Worksheet,
    workbook_id: u64,
    formats: &'a [(Format, bool)],
    meta: &'a mut SheetMeta,
    default_date_fmt: &'a Format,
    default_datetime_fmt: &'a Format,
    default_date_fmt_str: &'a str,
    default_datetime_fmt_str: &'a str,
    default_plain_fmt: &'a Format,
    escape_formulas: bool,
    large_integers: LargeIntegerPolicy,
    on_truncate: TruncatePolicy,
}

fn number_display_width(num: f64) -> f64 {
    if !num.is_finite() {
        return 0.0;
    }
    let abs = num.abs();
    let int_digits = if abs < 1.0 {
        1.0
    } else {
        abs.log10().floor() + 1.0
    };
    let sign = if num.is_sign_negative() { 1.0 } else { 0.0 };
    let commas = ((int_digits - 1.0) / 3.0).floor().max(0.0);
    let frac = if num.fract() == 0.0 { 0.0 } else { 3.0 };
    (int_digits + sign + commas + frac).min(24.0)
}

impl<'a> WriteCtx<'a> {
    fn write_number_value(
        &mut self,
        row: u32,
        col: u16,
        num: f64,
        fmt: Option<&Format>,
    ) -> Result<(), Error> {
        let ruby = self.ruby;
        if !num.is_finite() {
            return Err(Error::new(
                ruby.exception_arg_error(),
                format!("Excel numbers must be finite, got {num}"),
            ));
        }
        match fmt {
            Some(f) => self.ws.write_number_with_format(row, col, num, f),
            None => self.ws.write_number(row, col, num),
        }
        .map_err(|e| oxcel_err(ruby, e.to_string()))?;
        self.meta.record_width(col, number_display_width(num));
        Ok(())
    }

    fn write_string_with_policy(
        &mut self,
        row: u32,
        col: u16,
        text: &str,
        fmt: Option<&Format>,
        escape_formulas: bool,
    ) -> Result<(), Error> {
        let ruby = self.ruby;
        let policy = ExcelStringPolicy::with_truncate(escape_formulas, self.on_truncate);
        let normalized = normalize_excel_string_checked(text, policy).map_err(|msg| {
            data_loss_err(ruby, format!("row {}, col {}: {msg}", row + 1, col + 1))
        })?;
        if normalized.truncated && self.on_truncate == TruncatePolicy::Warn {
            emit_warning(
                ruby,
                &format!(
                    "Oxcel: truncated cell ({}, {}) string from {} to {} UTF-16 code units",
                    row + 1,
                    col + 1,
                    normalized.original_utf16_units,
                    policy.max_utf16_units
                ),
            )?;
        }
        match fmt {
            Some(f) => self
                .ws
                .write_string_with_format(row, col, normalized.text.as_ref(), f),
            None => self.ws.write_string(row, col, normalized.text.as_ref()),
        }
        .map_err(|e| oxcel_err(ruby, e.to_string()))?;
        self.meta
            .record_width(col, cjk_display_width(normalized.text.as_ref()));
        Ok(())
    }

    fn write_string_value(
        &mut self,
        row: u32,
        col: u16,
        text: &str,
        fmt: Option<&Format>,
    ) -> Result<(), Error> {
        self.write_string_with_policy(row, col, text, fmt, self.escape_formulas)
    }

    fn write_datetime_value(
        &mut self,
        row: u32,
        col: u16,
        val: Value,
        fmt: Option<(&Format, bool)>,
    ) -> Result<(), Error> {
        let ruby = self.ruby;
        let (y, m, d) = extract_excel_ymd(ruby, val)?;
        let h: u16 = val.funcall("hour", ())?;
        let min: u8 = val.funcall("min", ())?;
        let raw_sec: u8 = val.funcall("sec", ())?;
        let sec = raw_sec.min(59);
        let milli: u16 = if val.respond_to("nsec", false)? {
            let nsec: u32 = val.funcall("nsec", ())?;
            u16::try_from((nsec / 1_000_000) % 1000).unwrap_or(0)
        } else if val.respond_to("sec_fraction", false)? {
            let frac_val: Value = val.funcall("sec_fraction", ())?;
            let frac: f64 = frac_val.funcall("to_f", ())?;
            if frac.is_finite() && frac >= 0.0 {
                let ms = (frac * 1000.0).floor().clamp(0.0, 999.0);
                #[allow(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "ms is clamped to [0.0, 999.0]"
                )]
                {
                    ms as u16
                }
            } else {
                0
            }
        } else {
            0
        };
        let dt = WriteDateTime::from_ymd(y, m, d)
            .and_then(|dt| {
                if milli > 0 {
                    dt.and_hms_milli(h, min, sec, milli)
                } else {
                    dt.and_hms(h, min, sec)
                }
            })
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        let use_fmt = resolve_temporal_format(
            fmt,
            self.default_datetime_fmt,
            self.default_datetime_fmt_str,
        );
        self.ws
            .write_datetime_with_format(row, col, &dt, use_fmt.as_ref())
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
        self.meta.record_width(col, 19.0);
        Ok(())
    }

    fn verify_style_owner(
        &self,
        style_id: Option<usize>,
        style_wb_id: Option<u64>,
    ) -> Result<(), Error> {
        if style_id.is_some() {
            match style_wb_id {
                Some(owner) if self.workbook_id == 0 || owner == self.workbook_id => {}
                Some(_) => {
                    return Err(Error::new(
                        self.ruby.exception_arg_error(),
                        "Oxcel::Style belongs to a different Oxcel::Workbook",
                    ));
                }
                None => {
                    return Err(Error::new(
                        self.ruby.exception_arg_error(),
                        "Oxcel::Style is not bound to an Oxcel::Workbook",
                    ));
                }
            }
        } else if let Some(owner) = style_wb_id {
            if self.workbook_id != 0 && owner != self.workbook_id {
                return Err(Error::new(
                    self.ruby.exception_arg_error(),
                    "Oxcel::Style belongs to a different Oxcel::Workbook",
                ));
            }
        }
        Ok(())
    }

    fn write_cell(
        &mut self,
        row: u32,
        col: u16,
        mut val: Value,
        mut fmt_entry: Option<(&'a Format, bool)>,
    ) -> Result<(), Error> {
        let ruby = self.ruby;
        validate_row_index(ruby, row)?;
        let mut unwrap_depth = 0u8;
        while val.respond_to("_oxcel_cell_value", false)? && unwrap_depth < 16 {
            let inner_val: Value = val.funcall("_oxcel_cell_value", ())?;
            let inner_fmt_id: Option<usize> = val.funcall("_oxcel_cell_style_id", ())?;
            let style_wb_id: Option<u64> = if val.respond_to("_oxcel_cell_workbook_id", false)? {
                val.funcall("_oxcel_cell_workbook_id", ())?
            } else {
                None
            };
            self.verify_style_owner(inner_fmt_id, style_wb_id)?;
            val = inner_val;
            if let Some(id) = inner_fmt_id {
                fmt_entry = Some(lookup_format(ruby, self.formats, id)?);
            }
            unwrap_depth += 1;
        }
        if val.respond_to("_oxcel_cell_value", false)? {
            return Err(Error::new(
                ruby.exception_arg_error(),
                "nested Oxcel::Cell exceeds maximum depth (16)",
            ));
        }
        let fmt = fmt_entry.map(|(f, _)| f);
        if val.is_nil() {
            if let Some(f) = fmt {
                self.ws
                    .write_blank(row, col, f)
                    .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            }
            return Ok(());
        }

        let bool_val = if val.is_kind_of(ruby.class_true_class()) {
            Some(true)
        } else if val.is_kind_of(ruby.class_false_class()) {
            Some(false)
        } else {
            None
        };
        if let Some(b) = bool_val {
            match fmt {
                Some(f) => self.ws.write_boolean_with_format(row, col, b, f),
                None => self.ws.write_boolean(row, col, b),
            }
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            self.meta.record_width(col, 5.0);
            return Ok(());
        }

        if let Some(int_val) = Integer::from_value(val) {
            match int_val.to_i64() {
                Ok(i) if is_safe_excel_i64(i) => {
                    return self.write_number_value(row, col, i as f64, fmt);
                }
                Ok(i) => match self.large_integers {
                    LargeIntegerPolicy::Float => {
                        return self.write_number_value(row, col, i as f64, fmt);
                    }
                    LargeIntegerPolicy::String => {
                        let s = i.to_string();
                        return self.write_string_with_policy(row, col, &s, fmt, false);
                    }
                    LargeIntegerPolicy::Raise => {
                        return Err(data_loss_err(
                            ruby,
                            format!(
                                "row {}, col {}: integer {i} exceeds IEEE 754 exact integer limit (2^53 = {MAX_SAFE_EXCEL_INTEGER}); use large_integers: :string to store as text or :float to allow rounding",
                                row + 1,
                                col + 1
                            ),
                        ));
                    }
                },
                Err(_) => match self.large_integers {
                    LargeIntegerPolicy::Float => {
                        let num: f64 = val.funcall("to_f", ())?;
                        return self.write_number_value(row, col, num, fmt);
                    }
                    LargeIntegerPolicy::String => {
                        let s: String = val.funcall("to_s", ())?;
                        return self.write_string_with_policy(row, col, &s, fmt, false);
                    }
                    LargeIntegerPolicy::Raise => {
                        let s: String = val.funcall("to_s", ())?;
                        return Err(data_loss_err(
                            ruby,
                            format!(
                                "row {}, col {}: integer {s} exceeds IEEE 754 exact integer limit (2^53 = {MAX_SAFE_EXCEL_INTEGER}); use large_integers: :string to store as text or :float to allow rounding",
                                row + 1,
                                col + 1
                            ),
                        ));
                    }
                },
            }
        }

        if let Some(flt_val) = Float::from_value(val) {
            return self.write_number_value(row, col, flt_val.to_f64(), fmt);
        }

        if let Some(str_val) = RString::from_value(val) {
            // SAFETY: `str_val` is a live Ruby String read on the GVL-holding thread, and
            // `write_string_value` only copies `&str` into rust_xlsxwriter before any Ruby error
            // allocation occurs.
            if let Ok(s) = unsafe { str_val.as_str() } {
                return self.write_string_value(row, col, s, fmt);
            }
            let utf8: String = val.funcall("encode", ("UTF-8",))?;
            return self.write_string_value(row, col, &utf8, fmt);
        }

        if val.is_kind_of(ruby.class_time()) {
            return self.write_datetime_value(row, col, val, fmt_entry);
        }

        if val.respond_to("_oxcel_rich_segments", false)? {
            let segs_val: Value = val.funcall("_oxcel_rich_segments", ())?;
            let segs_arr = RArray::from_value(segs_val).ok_or_else(|| {
                Error::new(
                    ruby.exception_type_error(),
                    "rich_text segments must be an Array",
                )
            })?;
            let mut owned: Vec<(Option<usize>, String)> = Vec::with_capacity(segs_arr.len());
            let mut full_text = String::new();
            let mut checked_leading = false;
            for item in segs_arr.into_iter() {
                let pair = RArray::from_value(item).ok_or_else(|| {
                    Error::new(
                        ruby.exception_type_error(),
                        "each rich_text segment must be [text, style_id]",
                    )
                })?;
                let mut text: String = pair.entry(0)?;
                let style_id: Option<usize> = pair.entry(1)?;
                let style_wb_id: Option<u64> = if pair.len() >= 3 {
                    pair.entry(2)?
                } else {
                    None
                };
                self.verify_style_owner(style_id, style_wb_id)?;
                if text.is_empty() {
                    continue;
                }
                if !checked_leading {
                    let has_significant = text
                        .as_bytes()
                        .iter()
                        .any(|&b| b >= 0x20 || matches!(b, b'\t' | b'\r' | b'\n'));
                    if has_significant {
                        checked_leading = true;
                        if self.escape_formulas && needs_formula_escape(&text) {
                            if let Some((_, first_text)) = owned.first_mut() {
                                first_text.insert(0, '\'');
                                full_text.insert(0, '\'');
                            } else {
                                text.insert(0, '\'');
                            }
                        }
                    }
                }
                full_text.push_str(&text);
                owned.push((style_id, text));
            }
            if owned.is_empty() {
                return self.write_string_value(row, col, "", fmt);
            }
            let total_utf16 = full_text.encode_utf16().count();
            if total_utf16 > MAX_EXCEL_STRING_UTF16_UNITS {
                match self.on_truncate {
                    TruncatePolicy::Raise => {
                        return Err(data_loss_err(
                            ruby,
                            format!(
                                "row {}, col {}: cell string exceeds Excel's {MAX_EXCEL_STRING_UTF16_UNITS} UTF-16 character limit (got {total_utf16})",
                                row + 1,
                                col + 1
                            ),
                        ));
                    }
                    TruncatePolicy::Warn => {
                        emit_warning(
                            ruby,
                            &format!(
                                "Oxcel: truncated cell ({}, {}) rich_text from {total_utf16} to {MAX_EXCEL_STRING_UTF16_UNITS} UTF-16 code units",
                                row + 1,
                                col + 1
                            ),
                        )?;
                    }
                    TruncatePolicy::Truncate => {}
                }
                let mut remaining = MAX_EXCEL_STRING_UTF16_UNITS;
                let mut truncated_owned: Vec<(Option<usize>, String)> =
                    Vec::with_capacity(owned.len());
                full_text.clear();
                for (style_id, mut seg_text) in owned {
                    if remaining == 0 {
                        break;
                    }
                    let cut = utf16_truncate_byte_len(&seg_text, remaining);
                    let used = seg_text[..cut].encode_utf16().count();
                    remaining = remaining.saturating_sub(used);
                    if cut > 0 {
                        seg_text.truncate(cut);
                        full_text.push_str(&seg_text);
                        truncated_owned.push((style_id, seg_text));
                    }
                }
                owned = truncated_owned;
            }
            if owned.len() == 1 && (owned[0].0.is_none() || fmt.is_none()) {
                let (style_id, text) = &owned[0];
                let seg_fmt = match style_id {
                    Some(id) => Some(lookup_format(ruby, self.formats, *id)?.0),
                    None => fmt,
                };
                match seg_fmt {
                    Some(f) => self.ws.write_string_with_format(row, col, text.as_str(), f),
                    None => self.ws.write_string(row, col, text.as_str()),
                }
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
                self.meta.record_width(col, cjk_display_width(text));
                return Ok(());
            }
            let mut rich_refs: Vec<(&Format, &str)> = Vec::with_capacity(owned.len());
            for (style_id, text) in &owned {
                let seg_fmt = match style_id {
                    Some(id) => lookup_format(ruby, self.formats, *id)?.0,
                    None => self.default_plain_fmt,
                };
                rich_refs.push((seg_fmt, text.as_str()));
            }
            match fmt {
                Some(f) => self
                    .ws
                    .write_rich_string_with_format(row, col, &rich_refs, f),
                None => self.ws.write_rich_string(row, col, &rich_refs),
            }
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            self.meta.record_width(col, cjk_display_width(&full_text));
            return Ok(());
        }

        if val.respond_to("_oxcel_formula", false)? {
            let formula: String = val.funcall("_oxcel_formula", ())?;
            if formula.trim().is_empty() {
                return Err(Error::new(
                    ruby.exception_arg_error(),
                    "formula expression cannot be empty",
                ));
            }
            match fmt {
                Some(f) => self
                    .ws
                    .write_formula_with_format(row, col, formula.as_str(), f),
                None => self.ws.write_formula(row, col, formula.as_str()),
            }
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            return Ok(());
        }

        if let Ok(oxcel_mod) = ruby.class_object().const_get::<_, magnus::RModule>("Oxcel") {
            if let Ok(err_cls) = oxcel_mod.const_get::<_, magnus::RClass>("ErrorValue") {
                if val.is_kind_of(err_cls) {
                    let code: String = val.funcall("code", ())?;
                    let formula = Formula::new(&code).set_result(&code);
                    match fmt {
                        Some(f) => self.ws.write_formula_with_format(row, col, formula, f),
                        None => self.ws.write_formula(row, col, formula),
                    }
                    .map_err(|e| oxcel_err(ruby, e.to_string()))?;
                    self.meta.record_width(col, cjk_display_width(&code));
                    return Ok(());
                }
            }
        }

        if val.respond_to("_oxcel_url", false)? {
            let url_str: String = val.funcall("_oxcel_url", ())?;
            let text_opt: Option<String> = val.funcall("_oxcel_text", ())?;
            let explicit_text = text_opt.filter(|t| !t.is_empty());
            let default_display = strip_url_scheme_for_display(&url_str);
            let safe_text: Option<String> = if self.escape_formulas {
                match explicit_text {
                    Some(t) => Some(escape_formula_str(&t).into_owned()),
                    None => match escape_formula_str(&default_display) {
                        Cow::Owned(escaped) => Some(escaped),
                        Cow::Borrowed(_) => None,
                    },
                }
            } else {
                explicit_text
            };
            let display = safe_text.as_deref().unwrap_or(default_display.as_ref());
            let mut link = Url::new(&url_str);
            if let Some(ref t) = safe_text {
                link = link.set_text(t);
            }
            match fmt {
                Some(f) => self.ws.write_url_with_format(row, col, link, f),
                None => self.ws.write_url(row, col, link),
            }
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            self.meta.record_width(col, cjk_display_width(display));
            return Ok(());
        }

        if val.respond_to("_oxcel_time_serial", false)? {
            let serial: f64 = val.funcall("_oxcel_time_serial", ())?;
            let default_fmt = Format::new().set_num_format("hh:mm:ss");
            let use_fmt = resolve_temporal_format(fmt_entry, &default_fmt, "hh:mm:ss");
            self.ws
                .write_number_with_format(row, col, serial, use_fmt.as_ref())
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            self.meta.record_width(col, 8.0);
            return Ok(());
        }

        if val.respond_to("_oxcel_duration_serial", false)? {
            let serial: f64 = val.funcall("_oxcel_duration_serial", ())?;
            let default_fmt = Format::new().set_num_format("[h]:mm:ss");
            let use_fmt = resolve_temporal_format(fmt_entry, &default_fmt, "[h]:mm:ss");
            self.ws
                .write_number_with_format(row, col, serial, use_fmt.as_ref())
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            self.meta.record_width(col, 9.0);
            return Ok(());
        }

        if val.respond_to("year", false)?
            && val.respond_to("month", false)?
            && val.respond_to("day", false)?
        {
            if val.respond_to("hour", false)?
                && val.respond_to("min", false)?
                && val.respond_to("sec", false)?
            {
                return self.write_datetime_value(row, col, val, fmt_entry);
            }
            let (y, m, d) = extract_excel_ymd(ruby, val)?;
            let dt = WriteDateTime::from_ymd(y, m, d)
                .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
            let use_fmt = resolve_temporal_format(
                fmt_entry,
                self.default_date_fmt,
                self.default_date_fmt_str,
            );
            self.ws
                .write_datetime_with_format(row, col, &dt, use_fmt.as_ref())
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            self.meta.record_width(col, 10.0);
            return Ok(());
        }

        if val.is_kind_of(ruby.class_numeric()) {
            match val.funcall::<_, _, f64>("to_f", ()) {
                Ok(num) => return self.write_number_value(row, col, num, fmt),
                Err(e) => {
                    if !e.is_kind_of(ruby.exception_standard_error()) {
                        return Err(e);
                    }
                }
            }
        }

        let s: String = val.funcall("to_s", ())?;
        self.write_string_value(row, col, &s, fmt)
    }

    fn write_row(
        &mut self,
        row_idx: u32,
        values: RArray,
        row_fmt: Option<(&'a Format, bool)>,
        col_fmt_ids: &[Option<usize>],
    ) -> Result<(), Error> {
        let ruby = self.ruby;
        for (col_idx, raw_val) in values.into_iter().enumerate() {
            if col_idx > EXCEL_MAX_COL {
                return Err(Error::new(
                    ruby.exception_arg_error(),
                    format!("column index {col_idx} exceeds Excel maximum ({EXCEL_MAX_COL})"),
                ));
            }
            let col = u16::try_from(col_idx).map_err(|_| {
                Error::new(
                    ruby.exception_arg_error(),
                    format!("column index {col_idx} exceeds Excel maximum ({EXCEL_MAX_COL})"),
                )
            })?;
            let val = raw_val;
            let mut cell_fmt = row_fmt;

            if let Some(Some(id)) = col_fmt_ids.get(col_idx) {
                cell_fmt = Some(lookup_format(ruby, self.formats, *id)?);
            }

            self.write_cell(row_idx, col, val, cell_fmt)?;
        }
        Ok(())
    }
}

fn extract_col_fmt_ids(
    ruby: &Ruby,
    col_format_ids: Option<RArray>,
) -> Result<Vec<Option<usize>>, Error> {
    let mut out = Vec::new();
    if let Some(arr) = col_format_ids {
        out.reserve(arr.len());
        for item in arr.into_iter() {
            if item.is_nil() {
                out.push(None);
            } else {
                let id: usize = magnus::TryConvert::try_convert(item).map_err(|_| {
                    Error::new(
                        ruby.exception_type_error(),
                        "column format_id must be Integer or nil",
                    )
                })?;
                out.push(Some(id));
            }
        }
    }
    Ok(out)
}

fn validate_sheet_name(ruby: &Ruby, wb: &mut Workbook, name: &str) -> Result<(), Error> {
    if name.is_empty() {
        return Err(Error::new(
            ruby.exception_arg_error(),
            "worksheet name cannot be empty",
        ));
    }
    if name.encode_utf16().count() > 31 {
        return Err(Error::new(
            ruby.exception_arg_error(),
            format!("worksheet name {name:?} exceeds Excel's limit of 31 UTF-16 code units"),
        ));
    }
    if name.eq_ignore_ascii_case("history") {
        return Err(Error::new(
            ruby.exception_arg_error(),
            format!("worksheet name {name:?} is reserved by Excel"),
        ));
    }
    if name.starts_with('\'') || name.ends_with('\'') {
        return Err(Error::new(
            ruby.exception_arg_error(),
            format!("worksheet name {name:?} cannot start or end with an apostrophe"),
        ));
    }
    if name.chars().any(|ch| {
        ch < ' ' || ch == '\x7f' || matches!(ch, '[' | ']' | ':' | '*' | '?' | '/' | '\\')
    }) {
        return Err(Error::new(
            ruby.exception_arg_error(),
            format!("worksheet name {name:?} contains invalid Excel characters"),
        ));
    }
    let lowered = name.to_lowercase();
    if wb
        .worksheets()
        .iter()
        .any(|ws| ws.name().to_lowercase() == lowered)
    {
        return Err(Error::new(
            ruby.exception_arg_error(),
            format!("duplicate worksheet name {name:?} (case-insensitive)"),
        ));
    }
    Ok(())
}

impl NativeWriter {
    pub fn new(
        ruby: &Ruby,
        date_fmt: Option<String>,
        datetime_fmt: Option<String>,
        escape_formulas: bool,
        large_integers: String,
        on_truncate: String,
    ) -> Result<Self, Error> {
        let large_int_policy = parse_large_integer_policy(ruby, &large_integers)?;
        let truncate_policy = parse_truncate_policy(ruby, &on_truncate)?;
        let df = date_fmt.unwrap_or_else(|| "yyyy-mm-dd".to_string());
        let dtf = datetime_fmt.unwrap_or_else(|| "yyyy-mm-dd hh:mm:ss".to_string());
        let default_date_format = Format::new().set_num_format(&df);
        let default_datetime_format = Format::new().set_num_format(&dtf);
        Ok(Self {
            state: RefCell::new(WriterState {
                workbook: Some(Workbook::new()),
                workbook_id: 0,
                formats: Vec::new(),
                sheets: Vec::new(),
                default_date_format,
                default_datetime_format,
                default_date_fmt_str: df,
                default_datetime_fmt_str: dtf,
                default_plain_format: Format::new(),
                escape_formulas,
                large_integers: large_int_policy,
                on_truncate: truncate_policy,
            }),
        })
    }

    pub fn set_workbook_id(ruby: &Ruby, rb_self: &Self, id: u64) -> Result<(), Error> {
        let mut st = rb_self.borrow_state_mut(ruby)?;
        st.workbook_id = id;
        Ok(())
    }

    pub fn set_escape_formulas(ruby: &Ruby, rb_self: &Self, enabled: bool) -> Result<bool, Error> {
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let prev = st.escape_formulas;
        st.escape_formulas = enabled;
        Ok(prev)
    }

    pub fn set_large_integers(
        ruby: &Ruby,
        rb_self: &Self,
        policy: String,
    ) -> Result<String, Error> {
        let next = parse_large_integer_policy(ruby, &policy)?;
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let prev = st.large_integers.as_str().to_string();
        st.large_integers = next;
        Ok(prev)
    }

    pub fn set_on_truncate(ruby: &Ruby, rb_self: &Self, policy: String) -> Result<String, Error> {
        let next = parse_truncate_policy(ruby, &policy)?;
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let prev = st.on_truncate.as_str().to_string();
        st.on_truncate = next;
        Ok(prev)
    }

    pub fn is_closed(&self) -> bool {
        self.state
            .try_borrow()
            .map(|st| st.workbook.is_none())
            .unwrap_or(false)
    }

    fn borrow_state_mut(&self, ruby: &Ruby) -> Result<std::cell::RefMut<'_, WriterState>, Error> {
        self.state
            .try_borrow_mut()
            .map_err(|_| oxcel_err(ruby, "workbook is currently busy (re-entrant call)"))
    }

    fn with_worksheet<F>(&self, ruby: &Ruby, sheet_idx: usize, f: F) -> Result<(), Error>
    where
        F: FnOnce(&mut rust_xlsxwriter::Worksheet) -> Result<(), Error>,
    {
        let mut st = self.borrow_state_mut(ruby)?;
        let wb = st
            .workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        f(ws)
    }

    fn with_sheet_meta<T, F>(&self, ruby: &Ruby, sheet_idx: usize, f: F) -> Result<T, Error>
    where
        F: FnOnce(&mut rust_xlsxwriter::Worksheet, &mut SheetMeta) -> Result<T, Error>,
    {
        let mut st = self.borrow_state_mut(ruby)?;
        let WriterState {
            workbook, sheets, ..
        } = &mut *st;
        let wb = workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let meta = sheets.get_mut(sheet_idx).ok_or_else(|| {
            Error::new(
                ruby.exception_arg_error(),
                format!("invalid sheet index: {sheet_idx}"),
            )
        })?;
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        f(ws, meta)
    }

    fn with_write_ctx<T, F>(&self, ruby: &Ruby, sheet_idx: usize, f: F) -> Result<T, Error>
    where
        F: FnOnce(&mut WriteCtx<'_>) -> Result<T, Error>,
    {
        let mut st = self.borrow_state_mut(ruby)?;
        let WriterState {
            workbook,
            workbook_id,
            formats,
            sheets,
            default_date_format,
            default_datetime_format,
            default_date_fmt_str,
            default_datetime_fmt_str,
            default_plain_format,
            escape_formulas,
            large_integers,
            on_truncate,
        } = &mut *st;
        let wb = workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let meta = sheets.get_mut(sheet_idx).ok_or_else(|| {
            Error::new(
                ruby.exception_arg_error(),
                format!("invalid sheet index: {sheet_idx}"),
            )
        })?;
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        let mut ctx = WriteCtx {
            ruby,
            ws,
            workbook_id: *workbook_id,
            formats,
            meta,
            default_date_fmt: default_date_format,
            default_datetime_fmt: default_datetime_format,
            default_date_fmt_str,
            default_datetime_fmt_str,
            default_plain_fmt: default_plain_format,
            escape_formulas: *escape_formulas,
            large_integers: *large_integers,
            on_truncate: *on_truncate,
        };
        f(&mut ctx)
    }

    fn take_workbook_without_gvl<T, F, E>(&self, ruby: &Ruby, f: F, map_err: E) -> Result<T, Error>
    where
        F: FnOnce(&mut Workbook) -> Result<T, rust_xlsxwriter::XlsxError> + Send,
        T: Send,
        E: FnOnce(&Ruby, String) -> Error,
    {
        check_ints(ruby)?;
        let mut st = self.borrow_state_mut(ruby)?;
        let mut wb = st
            .workbook
            .take()
            .ok_or_else(|| closed_err(ruby, "workbook already saved"))?;
        drop(st);

        let (mut wb, res) = without_gvl(move || {
            let r = f(&mut wb);
            (wb, r)
        });
        match res {
            Ok(val) => Ok(val),
            Err(e) => {
                if let Ok(mut st) = self.state.try_borrow_mut() {
                    while st.sheets.len() < wb.worksheets().len() {
                        st.sheets.push(SheetMeta::new(false));
                    }
                    st.workbook = Some(wb);
                }
                Err(map_err(ruby, e.to_string()))
            }
        }
    }

    pub fn add_format(ruby: &Ruby, rb_self: &Self, opts: RHash) -> Result<usize, Error> {
        let st = rb_self.borrow_state_mut(ruby)?;
        if st.workbook.is_none() {
            return Err(closed_err(ruby, "workbook already closed"));
        }
        drop(st);
        let (fmt, has_num_fmt) = build_format(ruby, opts)?;
        let mut st = rb_self.borrow_state_mut(ruby)?;
        if st.workbook.is_none() {
            return Err(closed_err(ruby, "workbook already closed"));
        }
        let id = st.formats.len();
        st.formats.push((fmt, has_num_fmt));
        Ok(id)
    }

    pub fn add_sheet(
        ruby: &Ruby,
        rb_self: &Self,
        name: String,
        constant_memory: bool,
    ) -> Result<usize, Error> {
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let wb = st
            .workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        validate_sheet_name(ruby, wb, &name)?;
        let idx = wb.worksheets().len();
        let ws = if constant_memory {
            wb.add_worksheet_with_constant_memory()
                .map_err(|e| oxcel_err(ruby, e.to_string()))?
        } else {
            wb.add_worksheet()
        };
        ws.set_name(&name)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        st.sheets.push(SheetMeta::new(constant_memory));
        Ok(idx)
    }

    pub fn sheet_row_count(ruby: &Ruby, rb_self: &Self, sheet_idx: usize) -> Result<u32, Error> {
        let st = rb_self.borrow_state_mut(ruby)?;
        let meta = st.sheets.get(sheet_idx).ok_or_else(|| {
            Error::new(
                ruby.exception_arg_error(),
                format!("invalid sheet index: {sheet_idx}"),
            )
        })?;
        Ok(meta.row_count)
    }

    pub fn write_row(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        row_idx: u32,
        values: RArray,
        format_id: Option<usize>,
        col_format_ids: Option<RArray>,
    ) -> Result<(), Error> {
        validate_row_index(ruby, row_idx)?;
        let col_ids = extract_col_fmt_ids(ruby, col_format_ids)?;
        rb_self.with_write_ctx(ruby, sheet_idx, |ctx| {
            ctx.meta.check_row(ruby, row_idx, "write_row")?;
            let row_fmt = format_id
                .map(|id| lookup_format(ruby, ctx.formats, id))
                .transpose()?;
            ctx.write_row(row_idx, values, row_fmt, &col_ids)?;
            ctx.meta.record_row_write(row_idx);
            Ok(())
        })
    }

    pub fn write_rows(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        start_row: u32,
        rows: RArray,
        format_id: Option<usize>,
        col_format_ids: Option<RArray>,
    ) -> Result<usize, Error> {
        let col_ids = extract_col_fmt_ids(ruby, col_format_ids)?;
        rb_self.with_write_ctx(ruby, sheet_idx, |ctx| {
            if !rows.is_empty() {
                validate_row_index(ruby, start_row)?;
                ctx.meta.check_row(ruby, start_row, "write_rows")?;
            }
            let row_fmt = format_id
                .map(|id| lookup_format(ruby, ctx.formats, id))
                .transpose()?;
            let mut count = 0usize;
            for row_val in rows.into_iter() {
                let row_arr = RArray::from_value(row_val).ok_or_else(|| {
                    Error::new(ruby.exception_type_error(), "each row must be an Array")
                })?;
                let offset = u32::try_from(count).map_err(|_| {
                    Error::new(
                        ruby.exception_arg_error(),
                        "row count exceeds Excel maximum",
                    )
                })?;
                let row_idx = start_row.checked_add(offset).ok_or_else(|| {
                    Error::new(
                        ruby.exception_arg_error(),
                        "row index exceeds Excel maximum",
                    )
                })?;
                validate_row_index(ruby, row_idx)?;
                ctx.write_row(row_idx, row_arr, row_fmt, &col_ids)?;
                ctx.meta.record_row_write(row_idx);
                count += 1;
            }
            Ok(count)
        })
    }

    pub fn write_cell(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        row_idx: u32,
        col_idx: u16,
        val: Value,
        format_id: Option<usize>,
    ) -> Result<(), Error> {
        validate_row_index(ruby, row_idx)?;
        if usize::from(col_idx) > EXCEL_MAX_COL {
            return Err(Error::new(
                ruby.exception_arg_error(),
                format!("column index {col_idx} exceeds Excel maximum ({EXCEL_MAX_COL})"),
            ));
        }
        rb_self.with_write_ctx(ruby, sheet_idx, |ctx| {
            ctx.meta.check_row(ruby, row_idx, "write_cell")?;
            let fmt = format_id
                .map(|id| lookup_format(ruby, ctx.formats, id))
                .transpose()?;
            ctx.write_cell(row_idx, col_idx, val, fmt)?;
            ctx.meta.record_row_write(row_idx);
            Ok(())
        })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Ruby FFI method signature exposed via magnus"
    )]
    pub fn merge_range(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        first_row: u32,
        first_col: u16,
        last_row: u32,
        last_col: u16,
        text: String,
        format_id: Option<usize>,
    ) -> Result<(), Error> {
        validate_row_index(ruby, first_row)?;
        validate_row_index(ruby, last_row)?;
        rb_self.with_write_ctx(ruby, sheet_idx, |ctx| {
            ctx.meta.check_row(ruby, first_row, "merge_range")?;
            let fmt = match format_id {
                Some(id) => lookup_format(ruby, ctx.formats, id)?.0,
                None => ctx.default_plain_fmt,
            };
            let policy = ExcelStringPolicy::with_truncate(ctx.escape_formulas, ctx.on_truncate);
            let normalized = normalize_excel_string_checked(&text, policy).map_err(|msg| {
                data_loss_err(
                    ruby,
                    format!("row {}, col {}: {msg}", first_row + 1, first_col + 1),
                )
            })?;
            if normalized.truncated && ctx.on_truncate == TruncatePolicy::Warn {
                emit_warning(
                    ruby,
                    &format!(
                        "Oxcel: truncated merged cell ({}, {}) string from {} to {} UTF-16 code units",
                        first_row + 1,
                        first_col + 1,
                        normalized.original_utf16_units,
                        policy.max_utf16_units
                    ),
                )?;
            }
            ctx.ws
                .merge_range(
                    first_row,
                    first_col,
                    last_row,
                    last_col,
                    normalized.text.as_ref(),
                    fmt,
                )
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            ctx.meta.record_row_write(last_row);
            if first_col == last_col {
                ctx.meta
                    .record_width(first_col, cjk_display_width(normalized.text.as_ref()));
            }
            Ok(())
        })
    }

    pub fn autofilter(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        first_row: u32,
        first_col: u16,
        last_row: u32,
        last_col: u16,
    ) -> Result<(), Error> {
        rb_self.with_worksheet(ruby, sheet_idx, |ws| {
            ws.autofilter(first_row, first_col, last_row, last_col)
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            Ok(())
        })
    }

    pub fn set_column_width(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        col: u16,
        width: f64,
    ) -> Result<(), Error> {
        if !width.is_finite() || !(0.0..=255.0).contains(&width) {
            return Err(Error::new(
                ruby.exception_arg_error(),
                format!("column width must be a finite number in 0..=255, got {width}"),
            ));
        }
        rb_self.with_worksheet(ruby, sheet_idx, |ws| {
            ws.set_column_width(col, width)
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            Ok(())
        })
    }

    pub fn set_column_format(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        col: u16,
        format_id: usize,
    ) -> Result<(), Error> {
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let fmt = st
            .formats
            .get(format_id)
            .map(|(f, _)| f.clone())
            .ok_or_else(|| {
                Error::new(
                    ruby.exception_arg_error(),
                    format!("invalid style id: {format_id}"),
                )
            })?;
        let wb = st
            .workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        ws.set_column_format(col, &fmt)
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
        Ok(())
    }

    pub fn set_row_height(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        row: u32,
        height: f64,
    ) -> Result<(), Error> {
        validate_row_index(ruby, row)?;
        if !height.is_finite() || !(0.0..=409.0).contains(&height) {
            return Err(Error::new(
                ruby.exception_arg_error(),
                format!("row height must be a finite number in 0..=409, got {height}"),
            ));
        }
        rb_self.with_sheet_meta(ruby, sheet_idx, |ws, meta| {
            meta.check_row(ruby, row, "set_row_height")?;
            ws.set_row_height(row, height)
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            Ok(())
        })
    }

    pub fn set_freeze_panes(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        row: u32,
        col: u16,
    ) -> Result<(), Error> {
        rb_self.with_worksheet(ruby, sheet_idx, |ws| {
            ws.set_freeze_panes(row, col)
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            Ok(())
        })
    }

    pub fn autofit(ruby: &Ruby, rb_self: &Self, sheet_idx: usize) -> Result<(), Error> {
        rb_self.with_sheet_meta(ruby, sheet_idx, |ws, meta| {
            if meta.constant_memory {
                return apply_col_widths(ruby, ws, &meta.col_widths, 2.0, 2.0, 255.0);
            }
            ws.autofit();
            Ok(())
        })
    }

    pub fn autofit_cjk(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        min_width: Option<f64>,
        max_width: Option<f64>,
    ) -> Result<(), Error> {
        rb_self.with_sheet_meta(ruby, sheet_idx, |ws, meta| {
            if let Some(min_w) = min_width {
                if !min_w.is_finite() || !(0.0..=255.0).contains(&min_w) {
                    return Err(Error::new(
                        ruby.exception_arg_error(),
                        "min_width must be a finite number in 0..=255",
                    ));
                }
            }
            if let Some(max_w) = max_width {
                if !max_w.is_finite() || !(0.0..=255.0).contains(&max_w) {
                    return Err(Error::new(
                        ruby.exception_arg_error(),
                        "max_width must be a finite number in 0..=255",
                    ));
                }
            }
            let (min_w, max_w) = match (min_width, max_width) {
                (Some(lo), Some(hi)) => {
                    if lo > hi {
                        return Err(Error::new(
                            ruby.exception_arg_error(),
                            format!("min_width ({lo}) cannot be greater than max_width ({hi})"),
                        ));
                    }
                    (lo, hi)
                }
                (Some(lo), None) => (lo, 60.0_f64.max(lo)),
                (None, Some(hi)) => (8.0_f64.min(hi), hi),
                (None, None) => (8.0, 60.0),
            };
            apply_col_widths(ruby, ws, &meta.col_widths, 2.5, min_w, max_w)
        })
    }

    pub fn set_sheet_hidden(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        hidden: bool,
    ) -> Result<(), Error> {
        rb_self.with_worksheet(ruby, sheet_idx, |ws| {
            ws.set_hidden(hidden);
            Ok(())
        })
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "Ruby FFI method signature for image insertion"
    )]
    pub fn insert_image(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        row: u32,
        col: u16,
        source: Value,
        is_bytes: bool,
        opts: RHash,
    ) -> Result<(), Error> {
        rb_self.with_worksheet(ruby, sheet_idx, |ws| {
            apply_image(ruby, ws, row, col, source, is_bytes, opts)
        })
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "Ruby FFI method signature for worksheet table creation"
    )]
    pub fn add_table(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        first_row: u32,
        first_col: u16,
        last_row: u32,
        last_col: u16,
        opts: RHash,
    ) -> Result<(), Error> {
        validate_row_index(ruby, first_row)?;
        validate_row_index(ruby, last_row)?;
        rb_self.with_write_ctx(ruby, sheet_idx, |ctx| {
            ctx.meta.check_row(ruby, first_row, "add_table")?;
            apply_table(
                ruby,
                ctx.ws,
                (first_row, first_col, last_row, last_col),
                opts,
                ctx.escape_formulas,
            )?;
            ctx.meta.record_logical_row_end(last_row);
            Ok(())
        })
    }

    pub fn insert_chart(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        row: u32,
        col: u16,
        opts: RHash,
    ) -> Result<(), Error> {
        rb_self.with_worksheet(ruby, sheet_idx, |ws| apply_chart(ruby, ws, row, col, opts))
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "Ruby FFI method signature for conditional formatting"
    )]
    pub fn add_conditional_format(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        first_row: u32,
        first_col: u16,
        last_row: u32,
        last_col: u16,
        opts: RHash,
    ) -> Result<(), Error> {
        rb_self.with_write_ctx(ruby, sheet_idx, |ctx| {
            apply_conditional_format(
                ruby,
                ctx.ws,
                ctx.formats,
                (first_row, first_col, last_row, last_col),
                opts,
            )
        })
    }

    pub fn set_tab_color(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        hex: String,
    ) -> Result<(), Error> {
        let color = parse_color(ruby, &hex)?;
        rb_self.with_worksheet(ruby, sheet_idx, |ws| {
            ws.set_tab_color(color);
            Ok(())
        })
    }

    pub fn set_screen_gridlines(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        enable: bool,
    ) -> Result<(), Error> {
        rb_self.with_worksheet(ruby, sheet_idx, |ws| {
            ws.set_screen_gridlines(enable);
            Ok(())
        })
    }

    pub fn protect(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        password: Option<String>,
    ) -> Result<(), Error> {
        rb_self.with_worksheet(ruby, sheet_idx, |ws| {
            match password {
                Some(ref pw) => {
                    ws.protect_with_password(pw);
                }
                None => {
                    ws.protect();
                }
            }
            Ok(())
        })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Ruby FFI method signature exposed via magnus"
    )]
    pub fn insert_note(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        row: u32,
        col: u16,
        text: String,
        author: Option<String>,
        width: Option<u32>,
        height: Option<u32>,
    ) -> Result<(), Error> {
        if width == Some(0) {
            return Err(Error::new(
                ruby.exception_arg_error(),
                "note width must be > 0",
            ));
        }
        if height == Some(0) {
            return Err(Error::new(
                ruby.exception_arg_error(),
                "note height must be > 0",
            ));
        }
        rb_self.with_worksheet(ruby, sheet_idx, |ws| {
            let mut note = Note::new(&text);
            if let Some(ref name) = author {
                note = note.set_author(name);
            }
            if let Some(w) = width {
                note = note.set_width(w);
            }
            if let Some(h) = height {
                note = note.set_height(h);
            }
            ws.insert_note(row, col, &note)
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            Ok(())
        })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Ruby FFI method signature exposed via magnus"
    )]
    pub fn add_dropdown(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        first_row: u32,
        first_col: u16,
        last_row: u32,
        last_col: u16,
        values: Value,
        input_title: Option<String>,
        input_message: Option<String>,
        error_message: Option<String>,
    ) -> Result<(), Error> {
        if first_row > last_row || first_col > last_col {
            return Err(Error::new(
                ruby.exception_arg_error(),
                "dropdown range must have first_row <= last_row and first_col <= last_col",
            ));
        }
        let mut dv = if let Some(arr) = RArray::from_value(values) {
            if arr.is_empty() {
                return Err(Error::new(
                    ruby.exception_arg_error(),
                    "dropdown values array cannot be empty",
                ));
            }
            let mut items = Vec::with_capacity(arr.len());
            for item in arr.into_iter() {
                let s: String = item.funcall("to_s", ())?;
                if s.contains(',') {
                    return Err(Error::new(
                        ruby.exception_arg_error(),
                        format!(
                            "inline dropdown list item {s:?} cannot contain commas; use a range formula (e.g. Oxcel.formula(\"=Lists!$A$1:$A$2\")) instead"
                        ),
                    ));
                }
                items.push(s);
            }
            DataValidation::new()
                .allow_list_strings(&items)
                .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?
        } else if values.respond_to("_oxcel_formula", false)? {
            let expr: String = values.funcall("_oxcel_formula", ())?;
            if expr.trim().is_empty() {
                return Err(Error::new(
                    ruby.exception_arg_error(),
                    "dropdown formula cannot be empty",
                ));
            }
            DataValidation::new().allow_list_formula(Formula::new(expr))
        } else if let Some(str_val) = RString::from_value(values) {
            let expr = str_val.to_string()?;
            if expr.trim().is_empty() {
                return Err(Error::new(
                    ruby.exception_arg_error(),
                    "dropdown formula cannot be empty",
                ));
            }
            DataValidation::new().allow_list_formula(Formula::new(expr))
        } else {
            return Err(Error::new(
                ruby.exception_type_error(),
                "dropdown values must be an Array of strings, Oxcel::Formula, or range formula String",
            ));
        };

        if let Some(ref t) = input_title {
            dv = dv
                .set_input_title(t)
                .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        }
        if let Some(ref m) = input_message {
            dv = dv
                .set_input_message(m)
                .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        }
        if let Some(ref e) = error_message {
            dv = dv
                .set_error_message(e)
                .map_err(|err| Error::new(ruby.exception_arg_error(), err.to_string()))?;
        }
        rb_self.with_worksheet(ruby, sheet_idx, |ws| {
            ws.add_data_validation(first_row, first_col, last_row, last_col, &dv)
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            Ok(())
        })
    }

    pub fn set_page_setup(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        opts: RHash,
    ) -> Result<(), Error> {
        let mut orientation: Option<bool> = None;
        let mut paper_size: Option<u8> = None;
        let mut fit_to_pages: Option<(u16, u16)> = None;
        let mut repeat_rows: Option<(u32, u32)> = None;
        let mut print_gridlines: Option<bool> = None;
        let mut header: Option<String> = None;
        let mut footer: Option<String> = None;

        opts.foreach(|k: String, v: Value| {
            if v.is_nil() {
                return Ok(ForEach::Continue);
            }
            match k.as_str() {
                "orientation" => {
                    let o: String = magnus::TryConvert::try_convert(v)?;
                    match o.to_ascii_lowercase().as_str() {
                        "landscape" => orientation = Some(true),
                        "portrait" => orientation = Some(false),
                        other => {
                            return Err(Error::new(
                                ruby.exception_arg_error(),
                                format!(
                                    "unknown orientation: {other:?} (expected :landscape or :portrait)"
                                ),
                            ));
                        }
                    }
                }
                "paper_size" => {
                    let code: u8 = if let Some(i) = Integer::from_value(v) {
                        let c = i.to_u8()?;
                        if c == 0 {
                            return Err(Error::new(
                                ruby.exception_arg_error(),
                                "paper_size code must be >= 1",
                            ));
                        }
                        c
                    } else {
                        let s: String = magnus::TryConvert::try_convert(v)?;
                        match s.to_ascii_lowercase().as_str() {
                            "letter" => 1,
                            "legal" => 5,
                            "a3" => 8,
                            "a4" => 9,
                            "a5" => 11,
                            "b4" => 12,
                            "b5" => 13,
                            other => {
                                return Err(Error::new(
                                    ruby.exception_arg_error(),
                                    format!("unknown paper_size: {other:?}"),
                                ));
                            }
                        }
                    };
                    paper_size = Some(code);
                }
                "fit_to_pages" => {
                    let arr = RArray::from_value(v).ok_or_else(|| {
                        Error::new(
                            ruby.exception_type_error(),
                            "fit_to_pages expects [width, height]",
                        )
                    })?;
                    if arr.len() != 2 {
                        return Err(Error::new(
                            ruby.exception_arg_error(),
                            format!(
                                "fit_to_pages expects [width, height] (2 elements), got {}",
                                arr.len()
                            ),
                        ));
                    }
                    let w: u16 = arr.entry(0)?;
                    let h: u16 = arr.entry(1)?;
                    if w == 0 && h == 0 {
                        return Err(Error::new(
                            ruby.exception_arg_error(),
                            "fit_to_pages cannot be [0, 0]",
                        ));
                    }
                    fit_to_pages = Some((w, h));
                }
                "repeat_rows" => {
                    let arr = RArray::from_value(v).ok_or_else(|| {
                        Error::new(
                            ruby.exception_type_error(),
                            "repeat_rows expects [first, last]",
                        )
                    })?;
                    if arr.len() != 2 {
                        return Err(Error::new(
                            ruby.exception_arg_error(),
                            format!(
                                "repeat_rows expects [first, last] (2 elements), got {}",
                                arr.len()
                            ),
                        ));
                    }
                    let first: u32 = arr.entry(0)?;
                    let last: u32 = arr.entry(1)?;
                    if first > last {
                        return Err(Error::new(
                            ruby.exception_arg_error(),
                            format!("repeat_rows first ({first}) must be <= last ({last})"),
                        ));
                    }
                    repeat_rows = Some((first, last));
                }
                "print_gridlines" => {
                    print_gridlines = Some(magnus::TryConvert::try_convert(v)?);
                }
                "header" => {
                    let h: String = magnus::TryConvert::try_convert(v)?;
                    if h.encode_utf16().count() > 255 {
                        return Err(Error::new(
                            ruby.exception_arg_error(),
                            "page_setup header exceeds Excel's 255 UTF-16 character limit",
                        ));
                    }
                    header = Some(h);
                }
                "footer" => {
                    let f: String = magnus::TryConvert::try_convert(v)?;
                    if f.encode_utf16().count() > 255 {
                        return Err(Error::new(
                            ruby.exception_arg_error(),
                            "page_setup footer exceeds Excel's 255 UTF-16 character limit",
                        ));
                    }
                    footer = Some(f);
                }
                other => {
                    return Err(Error::new(
                        ruby.exception_arg_error(),
                        format!("unknown page_setup option: {other:?}"),
                    ));
                }
            }
            Ok(ForEach::Continue)
        })?;

        rb_self.with_worksheet(ruby, sheet_idx, |ws| {
            if let Some((first, last)) = repeat_rows {
                ws.set_repeat_rows(first, last)
                    .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
            }
            if let Some(landscape) = orientation {
                if landscape {
                    ws.set_landscape();
                } else {
                    ws.set_portrait();
                }
            }
            if let Some(code) = paper_size {
                ws.set_paper_size(code);
            }
            if let Some((w, h)) = fit_to_pages {
                ws.set_print_fit_to_pages(w, h);
            }
            if let Some(b) = print_gridlines {
                ws.set_print_gridlines(b);
            }
            if let Some(ref h) = header {
                ws.set_header(h);
            }
            if let Some(ref f) = footer {
                ws.set_footer(f);
            }
            Ok(())
        })
    }

    pub fn save(ruby: &Ruby, rb_self: &Self, path: String) -> Result<(), Error> {
        rb_self.take_workbook_without_gvl(ruby, move |wb| wb.save(&path), file_err)
    }

    pub fn to_bytes(ruby: &Ruby, rb_self: &Self) -> Result<RString, Error> {
        let buf = rb_self.take_workbook_without_gvl(ruby, Workbook::save_to_buffer, oxcel_err)?;
        Ok(ruby.str_from_slice(&buf))
    }
}
