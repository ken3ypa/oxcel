use std::borrow::Cow;
use std::cell::RefCell;

use magnus::{
    prelude::*, r_hash::ForEach, Error, Float, Integer, RArray, RHash, RString, Ruby, Value,
};
use rust_xlsxwriter::{
    DataValidation, ExcelDateTime as WriteDateTime, Format, Formula, Note, Url, Workbook,
};

use crate::error::{closed_err, file_err, oxcel_err};
use crate::format::{build_format, parse_color};
use crate::gvl::without_gvl;
use crate::rich::{
    add_conditional_format as apply_conditional_format, add_table as apply_table,
    cjk_display_width, insert_chart as apply_chart, insert_image as apply_image,
};

const EXCEL_MAX_COL: usize = 16_383;

fn escape_formula_str(s: &str) -> Cow<'_, str> {
    if matches!(
        s.as_bytes().first(),
        Some(b'=' | b'+' | b'-' | b'@' | b'\t' | b'\r' | b'\n')
    ) {
        Cow::Owned(format!("'{s}"))
    } else {
        Cow::Borrowed(s)
    }
}

struct WriterState {
    workbook: Option<Workbook>,
    workbook_id: u64,
    formats: Vec<Format>,
    sheet_col_widths: Vec<Vec<f64>>,
    default_date_format: Format,
    default_datetime_format: Format,
    default_plain_format: Format,
    escape_formulas: bool,
}

#[magnus::wrap(class = "Oxcel::NativeWriter", free_immediately, size)]
pub struct NativeWriter {
    state: RefCell<WriterState>,
}

struct WriteCtx<'a> {
    ruby: &'a Ruby,
    ws: &'a mut rust_xlsxwriter::Worksheet,
    workbook_id: u64,
    formats: &'a [Format],
    col_widths: &'a mut Vec<f64>,
    default_date_fmt: &'a Format,
    default_datetime_fmt: &'a Format,
    default_plain_fmt: &'a Format,
    escape_formulas: bool,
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
    fn record_width(&mut self, col: u16, width: f64) {
        let idx = usize::from(col);
        if idx >= self.col_widths.len() {
            self.col_widths.resize(idx + 1, 0.0);
        }
        if width > self.col_widths[idx] {
            self.col_widths[idx] = width;
        }
    }

    fn write_string_value(
        &mut self,
        row: u32,
        col: u16,
        text: &str,
        fmt: Option<&Format>,
    ) -> Result<(), Error> {
        let ruby = self.ruby;
        let sanitized = if self.escape_formulas {
            escape_formula_str(text)
        } else {
            Cow::Borrowed(text)
        };
        self.record_width(col, cjk_display_width(sanitized.as_ref()));
        match fmt {
            Some(f) => self
                .ws
                .write_string_with_format(row, col, sanitized.as_ref(), f),
            None => self.ws.write_string(row, col, sanitized.as_ref()),
        }
        .map_err(|e| oxcel_err(ruby, e.to_string()))?;
        Ok(())
    }

    fn write_datetime_value(
        &mut self,
        row: u32,
        col: u16,
        val: Value,
        fmt: Option<&Format>,
    ) -> Result<(), Error> {
        let ruby = self.ruby;
        let y: u16 = val.funcall("year", ())?;
        let m: u8 = val.funcall("month", ())?;
        let d: u8 = val.funcall("day", ())?;
        let h: u16 = val.funcall("hour", ())?;
        let min: u8 = val.funcall("min", ())?;
        let raw_sec: u8 = val.funcall("sec", ())?;
        let sec = raw_sec.min(59);
        let milli: u16 = if val.respond_to("nsec", false)? {
            let nsec: u32 = val.funcall("nsec", ())?;
            ((nsec / 1_000_000) % 1000) as u16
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
        let use_fmt = fmt.unwrap_or(self.default_datetime_fmt);
        self.record_width(col, 19.0);
        self.ws
            .write_datetime_with_format(row, col, &dt, use_fmt)
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
        Ok(())
    }

    fn verify_style_owner(&self, style_wb_id: Option<u64>) -> Result<(), Error> {
        if let Some(owner) = style_wb_id {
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
        mut fmt: Option<&'a Format>,
    ) -> Result<(), Error> {
        let ruby = self.ruby;
        let mut unwrap_depth = 0u8;
        while val.respond_to("_oxcel_cell_value", false)? && unwrap_depth < 16 {
            let inner_val: Value = val.funcall("_oxcel_cell_value", ())?;
            let inner_fmt_id: Option<usize> = val.funcall("_oxcel_cell_style_id", ())?;
            if val.respond_to("_oxcel_cell_workbook_id", false)? {
                let style_wb_id: Option<u64> = val.funcall("_oxcel_cell_workbook_id", ())?;
                self.verify_style_owner(style_wb_id)?;
            }
            val = inner_val;
            if let Some(id) = inner_fmt_id {
                fmt = Some(self.formats.get(id).ok_or_else(|| {
                    Error::new(
                        ruby.exception_arg_error(),
                        format!("invalid format_id: {id}"),
                    )
                })?);
            }
            unwrap_depth += 1;
        }
        if val.is_nil() {
            if let Some(f) = fmt {
                self.ws
                    .write_blank(row, col, f)
                    .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            }
            return Ok(());
        }

        if val.is_kind_of(ruby.class_true_class()) {
            self.record_width(col, 5.0);
            match fmt {
                Some(f) => self.ws.write_boolean_with_format(row, col, true, f),
                None => self.ws.write_boolean(row, col, true),
            }
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            return Ok(());
        }

        if val.is_kind_of(ruby.class_false_class()) {
            self.record_width(col, 5.0);
            match fmt {
                Some(f) => self.ws.write_boolean_with_format(row, col, false, f),
                None => self.ws.write_boolean(row, col, false),
            }
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            return Ok(());
        }

        if let Some(int_val) = Integer::from_value(val) {
            let num = match int_val.to_i64() {
                Ok(i) => i as f64,
                Err(_) => val.funcall("to_f", ())?,
            };
            self.record_width(col, number_display_width(num));
            match fmt {
                Some(f) => self.ws.write_number_with_format(row, col, num, f),
                None => self.ws.write_number(row, col, num),
            }
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            return Ok(());
        }

        if let Some(flt_val) = Float::from_value(val) {
            let num = flt_val.to_f64();
            self.record_width(col, number_display_width(num));
            match fmt {
                Some(f) => self.ws.write_number_with_format(row, col, num, f),
                None => self.ws.write_number(row, col, num),
            }
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            return Ok(());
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
            return self.write_datetime_value(row, col, val, fmt);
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
            let mut combined_width = 0.0_f64;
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
                if pair.len() >= 3 {
                    let style_wb_id: Option<u64> = pair.entry(2)?;
                    self.verify_style_owner(style_wb_id)?;
                }
                if text.is_empty() {
                    continue;
                }
                if !checked_leading {
                    checked_leading = true;
                    if self.escape_formulas {
                        text = escape_formula_str(&text).into_owned();
                    }
                }
                combined_width += cjk_display_width(&text);
                owned.push((style_id, text));
            }
            if owned.is_empty() {
                return self.write_string_value(row, col, "", fmt);
            }
            self.record_width(col, combined_width);
            let mut rich_refs: Vec<(&Format, &str)> = Vec::with_capacity(owned.len());
            for (style_id, text) in &owned {
                let seg_fmt = match style_id {
                    Some(id) => self.formats.get(*id).ok_or_else(|| {
                        Error::new(
                            ruby.exception_arg_error(),
                            format!("invalid format_id: {id}"),
                        )
                    })?,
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
            return Ok(());
        }

        if val.respond_to("_oxcel_formula", false)? {
            let formula: String = val.funcall("_oxcel_formula", ())?;
            match fmt {
                Some(f) => self
                    .ws
                    .write_formula_with_format(row, col, formula.as_str(), f),
                None => self.ws.write_formula(row, col, formula.as_str()),
            }
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            return Ok(());
        }

        if val.respond_to("_oxcel_url", false)? {
            let url_str: String = val.funcall("_oxcel_url", ())?;
            let text_opt: Option<String> = val.funcall("_oxcel_text", ())?;
            let safe_text: Option<String> = if self.escape_formulas {
                match text_opt {
                    Some(t) => Some(escape_formula_str(&t).into_owned()),
                    None => match escape_formula_str(&url_str) {
                        Cow::Owned(escaped) => Some(escaped),
                        Cow::Borrowed(_) => None,
                    },
                }
            } else {
                text_opt
            };
            let display = safe_text.as_deref().unwrap_or(url_str.as_str());
            self.record_width(col, cjk_display_width(display));
            let mut link = Url::new(&url_str);
            if let Some(ref t) = safe_text {
                link = link.set_text(t);
            }
            match fmt {
                Some(f) => self.ws.write_url_with_format(row, col, link, f),
                None => self.ws.write_url(row, col, link),
            }
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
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
                return self.write_datetime_value(row, col, val, fmt);
            }
            let y: u16 = val.funcall("year", ())?;
            let m: u8 = val.funcall("month", ())?;
            let d: u8 = val.funcall("day", ())?;
            let dt = WriteDateTime::from_ymd(y, m, d)
                .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
            let use_fmt = fmt.unwrap_or(self.default_date_fmt);
            self.record_width(col, 10.0);
            self.ws
                .write_datetime_with_format(row, col, &dt, use_fmt)
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            return Ok(());
        }

        if val.is_kind_of(ruby.class_numeric()) {
            if let Ok(num) = val.funcall::<_, _, f64>("to_f", ()) {
                self.record_width(col, number_display_width(num));
                match fmt {
                    Some(f) => self.ws.write_number_with_format(row, col, num, f),
                    None => self.ws.write_number(row, col, num),
                }
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
                return Ok(());
            }
        }

        let s: String = val.funcall("to_s", ())?;
        self.write_string_value(row, col, &s, fmt)
    }

    fn write_row(
        &mut self,
        row_idx: u32,
        values: RArray,
        row_fmt: Option<&'a Format>,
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
                cell_fmt = Some(self.formats.get(*id).ok_or_else(|| {
                    Error::new(
                        ruby.exception_arg_error(),
                        format!("invalid format_id: {id}"),
                    )
                })?);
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
    if name.chars().count() > 31 {
        return Err(Error::new(
            ruby.exception_arg_error(),
            format!("worksheet name {name:?} exceeds Excel's limit of 31 characters"),
        ));
    }
    if name.starts_with('\'') || name.ends_with('\'') {
        return Err(Error::new(
            ruby.exception_arg_error(),
            format!("worksheet name {name:?} cannot start or end with an apostrophe"),
        ));
    }
    if name
        .chars()
        .any(|ch| matches!(ch, '[' | ']' | ':' | '*' | '?' | '/' | '\\' | '\0'))
    {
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
        date_fmt: Option<String>,
        datetime_fmt: Option<String>,
        escape_formulas: bool,
    ) -> Self {
        let df = date_fmt.unwrap_or_else(|| "yyyy-mm-dd".to_string());
        let dtf = datetime_fmt.unwrap_or_else(|| "yyyy-mm-dd hh:mm:ss".to_string());
        Self {
            state: RefCell::new(WriterState {
                workbook: Some(Workbook::new()),
                workbook_id: 0,
                formats: Vec::new(),
                sheet_col_widths: Vec::new(),
                default_date_format: Format::new().set_num_format(&df),
                default_datetime_format: Format::new().set_num_format(&dtf),
                default_plain_format: Format::new(),
                escape_formulas,
            }),
        }
    }

    pub fn set_workbook_id(ruby: &Ruby, rb_self: &Self, id: u64) -> Result<(), Error> {
        let mut st = rb_self.borrow_state_mut(ruby)?;
        st.workbook_id = id;
        Ok(())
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

    pub fn add_format(ruby: &Ruby, rb_self: &Self, opts: RHash) -> Result<usize, Error> {
        let st = rb_self.borrow_state_mut(ruby)?;
        if st.workbook.is_none() {
            return Err(closed_err(ruby, "workbook already closed"));
        }
        drop(st);
        let fmt = build_format(ruby, opts)?;
        let mut st = rb_self.borrow_state_mut(ruby)?;
        if st.workbook.is_none() {
            return Err(closed_err(ruby, "workbook already closed"));
        }
        let id = st.formats.len();
        st.formats.push(fmt);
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
        st.sheet_col_widths.push(Vec::new());
        Ok(idx)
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
        let col_ids = extract_col_fmt_ids(ruby, col_format_ids)?;
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let WriterState {
            workbook,
            workbook_id,
            formats,
            sheet_col_widths,
            default_date_format,
            default_datetime_format,
            default_plain_format,
            escape_formulas,
        } = &mut *st;
        let wb = workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let row_fmt = match format_id {
            Some(id) => Some(formats.get(id).ok_or_else(|| {
                Error::new(
                    ruby.exception_arg_error(),
                    format!("invalid format_id: {id}"),
                )
            })?),
            None => None,
        };
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        let col_widths = sheet_col_widths.get_mut(sheet_idx).ok_or_else(|| {
            Error::new(
                ruby.exception_arg_error(),
                format!("invalid sheet index: {sheet_idx}"),
            )
        })?;

        let mut ctx = WriteCtx {
            ruby,
            ws,
            workbook_id: *workbook_id,
            formats,
            col_widths,
            default_date_fmt: default_date_format,
            default_datetime_fmt: default_datetime_format,
            default_plain_fmt: default_plain_format,
            escape_formulas: *escape_formulas,
        };
        ctx.write_row(row_idx, values, row_fmt, &col_ids)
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
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let WriterState {
            workbook,
            workbook_id,
            formats,
            sheet_col_widths,
            default_date_format,
            default_datetime_format,
            default_plain_format,
            escape_formulas,
        } = &mut *st;
        let wb = workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let row_fmt = match format_id {
            Some(id) => Some(formats.get(id).ok_or_else(|| {
                Error::new(
                    ruby.exception_arg_error(),
                    format!("invalid format_id: {id}"),
                )
            })?),
            None => None,
        };
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        let col_widths = sheet_col_widths.get_mut(sheet_idx).ok_or_else(|| {
            Error::new(
                ruby.exception_arg_error(),
                format!("invalid sheet index: {sheet_idx}"),
            )
        })?;

        let mut ctx = WriteCtx {
            ruby,
            ws,
            workbook_id: *workbook_id,
            formats,
            col_widths,
            default_date_fmt: default_date_format,
            default_datetime_fmt: default_datetime_format,
            default_plain_fmt: default_plain_format,
            escape_formulas: *escape_formulas,
        };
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
            ctx.write_row(row_idx, row_arr, row_fmt, &col_ids)?;
            count += 1;
        }
        Ok(count)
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
        if col_idx as usize > EXCEL_MAX_COL {
            return Err(Error::new(
                ruby.exception_arg_error(),
                format!("column index {col_idx} exceeds Excel maximum ({EXCEL_MAX_COL})"),
            ));
        }
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let WriterState {
            workbook,
            workbook_id,
            formats,
            sheet_col_widths,
            default_date_format,
            default_datetime_format,
            default_plain_format,
            escape_formulas,
        } = &mut *st;
        let wb = workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let fmt = match format_id {
            Some(id) => Some(formats.get(id).ok_or_else(|| {
                Error::new(
                    ruby.exception_arg_error(),
                    format!("invalid format_id: {id}"),
                )
            })?),
            None => None,
        };
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        let col_widths = sheet_col_widths.get_mut(sheet_idx).ok_or_else(|| {
            Error::new(
                ruby.exception_arg_error(),
                format!("invalid sheet index: {sheet_idx}"),
            )
        })?;

        let mut ctx = WriteCtx {
            ruby,
            ws,
            workbook_id: *workbook_id,
            formats,
            col_widths,
            default_date_fmt: default_date_format,
            default_datetime_fmt: default_datetime_format,
            default_plain_fmt: default_plain_format,
            escape_formulas: *escape_formulas,
        };
        ctx.write_cell(row_idx, col_idx, val, fmt)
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
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let WriterState {
            workbook,
            formats,
            sheet_col_widths,
            default_plain_format,
            escape_formulas,
            ..
        } = &mut *st;
        let wb = workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let fmt = match format_id {
            Some(id) => formats.get(id).ok_or_else(|| {
                Error::new(
                    ruby.exception_arg_error(),
                    format!("invalid format_id: {id}"),
                )
            })?,
            None => default_plain_format,
        };
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        let sanitized = if *escape_formulas {
            escape_formula_str(&text)
        } else {
            Cow::Borrowed(text.as_str())
        };
        if first_col == last_col {
            if let Some(col_widths) = sheet_col_widths.get_mut(sheet_idx) {
                let idx = usize::from(first_col);
                if idx >= col_widths.len() {
                    col_widths.resize(idx + 1, 0.0);
                }
                let width = cjk_display_width(sanitized.as_ref());
                if width > col_widths[idx] {
                    col_widths[idx] = width;
                }
            }
        }
        ws.merge_range(
            first_row,
            first_col,
            last_row,
            last_col,
            sanitized.as_ref(),
            fmt,
        )
        .map_err(|e| oxcel_err(ruby, e.to_string()))?;
        Ok(())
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
        if !width.is_finite() || width < 0.0 {
            return Err(Error::new(
                ruby.exception_arg_error(),
                format!("column width must be a finite number >= 0, got {width}"),
            ));
        }
        rb_self.with_worksheet(ruby, sheet_idx, |ws| {
            ws.set_column_width(col, width)
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            Ok(())
        })
    }

    pub fn set_row_height(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        row: u32,
        height: f64,
    ) -> Result<(), Error> {
        if !height.is_finite() || height < 0.0 {
            return Err(Error::new(
                ruby.exception_arg_error(),
                format!("row height must be a finite number >= 0, got {height}"),
            ));
        }
        rb_self.with_worksheet(ruby, sheet_idx, |ws| {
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
        rb_self.with_worksheet(ruby, sheet_idx, |ws| {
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
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let WriterState {
            workbook,
            sheet_col_widths,
            ..
        } = &mut *st;
        let wb = workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        let widths = sheet_col_widths.get(sheet_idx).ok_or_else(|| {
            Error::new(
                ruby.exception_arg_error(),
                format!("invalid sheet index: {sheet_idx}"),
            )
        })?;
        if let Some(min_w) = min_width {
            if !min_w.is_finite() || min_w < 0.0 {
                return Err(Error::new(
                    ruby.exception_arg_error(),
                    "min_width must be a finite number >= 0",
                ));
            }
        }
        if let Some(max_w) = max_width {
            if !max_w.is_finite() || max_w < 0.0 {
                return Err(Error::new(
                    ruby.exception_arg_error(),
                    "max_width must be a finite number >= 0",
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
        for (col_idx, raw_width) in widths.iter().enumerate() {
            if *raw_width <= 0.0 {
                continue;
            }
            if let Ok(col) = u16::try_from(col_idx) {
                let target = (*raw_width + 2.5).clamp(min_w, max_w);
                ws.set_column_width(col, target)
                    .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            }
        }
        Ok(())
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
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let escape_formulas = st.escape_formulas;
        let wb = st
            .workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        apply_table(
            ruby,
            ws,
            (first_row, first_col, last_row, last_col),
            opts,
            escape_formulas,
        )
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
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let WriterState {
            workbook, formats, ..
        } = &mut *st;
        let wb = workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        apply_conditional_format(
            ruby,
            ws,
            formats,
            (first_row, first_col, last_row, last_col),
            opts,
        )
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
        let mut dv = if let Some(arr) = RArray::from_value(values) {
            let mut items = Vec::with_capacity(arr.len());
            for item in arr.into_iter() {
                let s: String = item.funcall("to_s", ())?;
                items.push(s);
            }
            DataValidation::new()
                .allow_list_strings(&items)
                .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?
        } else if values.respond_to("_oxcel_formula", false)? {
            let expr: String = values.funcall("_oxcel_formula", ())?;
            DataValidation::new().allow_list_formula(Formula::new(expr))
        } else if let Some(str_val) = RString::from_value(values) {
            let expr = str_val.to_string()?;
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
        rb_self.with_worksheet(ruby, sheet_idx, |ws| {
            opts.foreach(|k: String, v: Value| {
                if v.is_nil() {
                    return Ok(ForEach::Continue);
                }
                match k.as_str() {
                    "orientation" => {
                        let o: String = magnus::TryConvert::try_convert(v)?;
                        match o.as_str() {
                            "landscape" => {
                                ws.set_landscape();
                            }
                            "portrait" => {
                                ws.set_portrait();
                            }
                            other => {
                                return Err(Error::new(
                                    ruby.exception_arg_error(),
                                    format!("unknown orientation: {other:?} (expected :landscape or :portrait)"),
                                ));
                            }
                        }
                    }
                    "paper_size" => {
                        let code: u8 = if let Some(i) = Integer::from_value(v) {
                            i.to_u8()?
                        } else {
                            let s: String = magnus::TryConvert::try_convert(v)?;
                            match s.as_str() {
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
                        ws.set_paper_size(code);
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
                        ws.set_print_fit_to_pages(w, h);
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
                        ws.set_repeat_rows(first, last)
                            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
                    }
                    "print_gridlines" => {
                        let b: bool = magnus::TryConvert::try_convert(v)?;
                        ws.set_print_gridlines(b);
                    }
                    "header" => {
                        let h: String = magnus::TryConvert::try_convert(v)?;
                        ws.set_header(&h);
                    }
                    "footer" => {
                        let f: String = magnus::TryConvert::try_convert(v)?;
                        ws.set_footer(&f);
                    }
                    other => {
                        return Err(Error::new(
                            ruby.exception_arg_error(),
                            format!("unknown page_setup option: {other:?}"),
                        ));
                    }
                }
                Ok(ForEach::Continue)
            })
        })
    }

    pub fn save(ruby: &Ruby, rb_self: &Self, path: String) -> Result<(), Error> {
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let mut wb = st
            .workbook
            .take()
            .ok_or_else(|| closed_err(ruby, "workbook already saved"))?;
        drop(st);

        without_gvl(move || wb.save(&path)).map_err(|e| file_err(ruby, e.to_string()))?;
        Ok(())
    }

    pub fn to_bytes(ruby: &Ruby, rb_self: &Self) -> Result<RString, Error> {
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let mut wb = st
            .workbook
            .take()
            .ok_or_else(|| closed_err(ruby, "workbook already saved"))?;
        drop(st);

        let buf =
            without_gvl(move || wb.save_to_buffer()).map_err(|e| oxcel_err(ruby, e.to_string()))?;
        Ok(ruby.str_from_slice(&buf))
    }
}
