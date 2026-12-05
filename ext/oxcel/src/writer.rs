use std::cell::RefCell;

use magnus::{prelude::*, r_hash::ForEach, Error, Float, Integer, RArray, RHash, RString, Ruby, Value};
use rust_xlsxwriter::{
    DataValidation, ExcelDateTime as WriteDateTime, Format, Note, Url, Workbook,
};

use crate::error::{closed_err, file_err, oxcel_err};
use crate::format::{build_format, parse_color};

const EXCEL_MAX_COL: usize = 16_383; // Column XFD (16,384 columns, 0-indexed)

struct WriterState {
    workbook: Option<Workbook>,
    formats: Vec<Format>,
    default_date_format: Format,
    default_datetime_format: Format,
    default_plain_format: Format,
}

#[magnus::wrap(class = "Oxcel::NativeWriter", free_immediately, size)]
pub struct NativeWriter {
    state: RefCell<WriterState>,
}

struct WriteCtx<'a> {
    ruby: &'a Ruby,
    ws: &'a mut rust_xlsxwriter::Worksheet,
    formats: &'a [Format],
    default_date_fmt: &'a Format,
    default_datetime_fmt: &'a Format,
}

impl<'a> WriteCtx<'a> {
    fn write_cell(
        &mut self,
        row: u32,
        col: u16,
        val: Value,
        fmt: Option<&Format>,
    ) -> Result<(), Error> {
        let ruby = self.ruby;
        if val.is_nil() {
            if let Some(f) = fmt {
                self.ws
                    .write_blank(row, col, f)
                    .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            }
            return Ok(());
        }

        if val.is_kind_of(ruby.class_true_class()) {
            match fmt {
                Some(f) => self.ws.write_boolean_with_format(row, col, true, f),
                None => self.ws.write_boolean(row, col, true),
            }
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            return Ok(());
        }

        if val.is_kind_of(ruby.class_false_class()) {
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
            match fmt {
                Some(f) => self.ws.write_number_with_format(row, col, num, f),
                None => self.ws.write_number(row, col, num),
            }
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            return Ok(());
        }

        if let Some(flt_val) = Float::from_value(val) {
            let num = flt_val.to_f64();
            match fmt {
                Some(f) => self.ws.write_number_with_format(row, col, num, f),
                None => self.ws.write_number(row, col, num),
            }
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            return Ok(());
        }

        if let Some(str_val) = RString::from_value(val) {
            if let Ok(s) = unsafe { str_val.as_str() } {
                match fmt {
                    Some(f) => self.ws.write_string_with_format(row, col, s, f),
                    None => self.ws.write_string(row, col, s),
                }
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            } else {
                let utf8: String = val.funcall("encode", ("UTF-8",))?;
                match fmt {
                    Some(f) => self.ws.write_string_with_format(row, col, &utf8, f),
                    None => self.ws.write_string(row, col, &utf8),
                }
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            }
            return Ok(());
        }

        if val.is_kind_of(ruby.class_time()) {
            let y: u16 = val.funcall("year", ())?;
            let m: u8 = val.funcall("month", ())?;
            let d: u8 = val.funcall("day", ())?;
            let h: u16 = val.funcall("hour", ())?;
            let min: u8 = val.funcall("min", ())?;
            let sec: u8 = val.funcall("sec", ())?;
            let dt = WriteDateTime::from_ymd(y, m, d)
                .and_then(|dt| dt.and_hms(h, min, sec))
                .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
            let use_fmt = fmt.unwrap_or(self.default_datetime_fmt);
            self.ws
                .write_datetime_with_format(row, col, &dt, use_fmt)
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            return Ok(());
        }

        if val.respond_to("_oxcel_formula", false)? {
            let formula: String = val.funcall("_oxcel_formula", ())?;
            match fmt {
                Some(f) => self.ws.write_formula_with_format(row, col, formula.as_str(), f),
                None => self.ws.write_formula(row, col, formula.as_str()),
            }
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            return Ok(());
        }

        if val.respond_to("_oxcel_url", false)? {
            let url_str: String = val.funcall("_oxcel_url", ())?;
            let text_opt: Option<String> = val.funcall("_oxcel_text", ())?;
            let mut link = Url::new(&url_str);
            if let Some(ref t) = text_opt {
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
            let y: u16 = val.funcall("year", ())?;
            let m: u8 = val.funcall("month", ())?;
            let d: u8 = val.funcall("day", ())?;
            if val.respond_to("hour", false)?
                && val.respond_to("min", false)?
                && val.respond_to("sec", false)?
            {
                let h: u16 = val.funcall("hour", ())?;
                let min: u8 = val.funcall("min", ())?;
                let sec: u8 = val.funcall("sec", ())?;
                let dt = WriteDateTime::from_ymd(y, m, d)
                    .and_then(|dt| dt.and_hms(h, min, sec))
                    .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
                let use_fmt = fmt.unwrap_or(self.default_datetime_fmt);
                self.ws
                    .write_datetime_with_format(row, col, &dt, use_fmt)
                    .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            } else {
                let dt = WriteDateTime::from_ymd(y, m, d)
                    .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
                let use_fmt = fmt.unwrap_or(self.default_date_fmt);
                self.ws
                    .write_datetime_with_format(row, col, &dt, use_fmt)
                    .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            }
            return Ok(());
        }

        if val.is_kind_of(ruby.class_numeric()) {
            let num: f64 = val.funcall("to_f", ())?;
            match fmt {
                Some(f) => self.ws.write_number_with_format(row, col, num, f),
                None => self.ws.write_number(row, col, num),
            }
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            return Ok(());
        }

        let s: String = val.funcall("to_s", ())?;
        match fmt {
            Some(f) => self.ws.write_string_with_format(row, col, &s, f),
            None => self.ws.write_string(row, col, &s),
        }
        .map_err(|e| oxcel_err(ruby, e.to_string()))?;
        Ok(())
    }

    fn write_row(
        &mut self,
        row_idx: u32,
        values: RArray,
        row_fmt: Option<&Format>,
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
            let col = col_idx as u16;
            let mut val = raw_val;
            let mut cell_fmt = row_fmt;

            if let Some(Some(id)) = col_fmt_ids.get(col_idx) {
                cell_fmt = Some(self.formats.get(*id).ok_or_else(|| {
                    Error::new(ruby.exception_arg_error(), format!("invalid format_id: {id}"))
                })?);
            }

            if val.respond_to("_oxcel_cell_value", false)? {
                let inner_val: Value = val.funcall("_oxcel_cell_value", ())?;
                let inner_fmt_id: Option<usize> = val.funcall("_oxcel_cell_style_id", ())?;
                val = inner_val;
                if let Some(id) = inner_fmt_id {
                    cell_fmt = Some(self.formats.get(id).ok_or_else(|| {
                        Error::new(ruby.exception_arg_error(), format!("invalid format_id: {id}"))
                    })?);
                }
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

impl NativeWriter {
    pub fn new(date_fmt: Option<String>, datetime_fmt: Option<String>) -> Self {
        let df = date_fmt.unwrap_or_else(|| "yyyy-mm-dd".to_string());
        let dtf = datetime_fmt.unwrap_or_else(|| "yyyy-mm-dd hh:mm:ss".to_string());
        Self {
            state: RefCell::new(WriterState {
                workbook: Some(Workbook::new()),
                formats: Vec::new(),
                default_date_format: Format::new().set_num_format(&df),
                default_datetime_format: Format::new().set_num_format(&dtf),
                default_plain_format: Format::new(),
            }),
        }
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
        let fmt = build_format(ruby, opts)?;
        let mut st = rb_self.borrow_state_mut(ruby)?;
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
        let idx = wb.worksheets().len();
        let ws = if constant_memory {
            wb.add_worksheet_with_constant_memory()
                .map_err(|e| oxcel_err(ruby, e.to_string()))?
        } else {
            wb.add_worksheet()
        };
        ws.set_name(&name)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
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
            formats,
            default_date_format,
            default_datetime_format,
            ..
        } = &mut *st;
        let wb = workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let row_fmt = match format_id {
            Some(id) => Some(formats.get(id).ok_or_else(|| {
                Error::new(ruby.exception_arg_error(), format!("invalid format_id: {id}"))
            })?),
            None => None,
        };
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;

        let mut ctx = WriteCtx {
            ruby,
            ws,
            formats,
            default_date_fmt: default_date_format,
            default_datetime_fmt: default_datetime_format,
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
            formats,
            default_date_format,
            default_datetime_format,
            ..
        } = &mut *st;
        let wb = workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let row_fmt = match format_id {
            Some(id) => Some(formats.get(id).ok_or_else(|| {
                Error::new(ruby.exception_arg_error(), format!("invalid format_id: {id}"))
            })?),
            None => None,
        };
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;

        let mut ctx = WriteCtx {
            ruby,
            ws,
            formats,
            default_date_fmt: default_date_format,
            default_datetime_fmt: default_datetime_format,
        };
        let mut count = 0usize;
        for row_val in rows.into_iter() {
            let row_arr = RArray::from_value(row_val).ok_or_else(|| {
                Error::new(ruby.exception_type_error(), "each row must be an Array")
            })?;
            ctx.write_row(start_row + count as u32, row_arr, row_fmt, &col_ids)?;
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
            formats,
            default_date_format,
            default_datetime_format,
            ..
        } = &mut *st;
        let wb = workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let fmt = match format_id {
            Some(id) => Some(formats.get(id).ok_or_else(|| {
                Error::new(ruby.exception_arg_error(), format!("invalid format_id: {id}"))
            })?),
            None => None,
        };
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;

        let mut ctx = WriteCtx {
            ruby,
            ws,
            formats,
            default_date_fmt: default_date_format,
            default_datetime_fmt: default_datetime_format,
        };
        ctx.write_cell(row_idx, col_idx, val, fmt)
    }

    #[allow(clippy::too_many_arguments)]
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
            default_plain_format,
            ..
        } = &mut *st;
        let wb = workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let fmt = match format_id {
            Some(id) => formats.get(id).ok_or_else(|| {
                Error::new(ruby.exception_arg_error(), format!("invalid format_id: {id}"))
            })?,
            None => default_plain_format,
        };
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        ws.merge_range(first_row, first_col, last_row, last_col, &text, fmt)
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

    pub fn insert_note(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        row: u32,
        col: u16,
        text: String,
    ) -> Result<(), Error> {
        rb_self.with_worksheet(ruby, sheet_idx, |ws| {
            let note = Note::new(&text);
            ws.insert_note(row, col, &note)
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            Ok(())
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_dropdown(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        first_row: u32,
        first_col: u16,
        last_row: u32,
        last_col: u16,
        values: Vec<String>,
        input_title: Option<String>,
        input_message: Option<String>,
        error_message: Option<String>,
    ) -> Result<(), Error> {
        let mut dv = DataValidation::new()
            .allow_list_strings(&values)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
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
        wb.save(&path)
            .map_err(|e| file_err(ruby, e.to_string()))?;
        Ok(())
    }

    pub fn to_bytes(ruby: &Ruby, rb_self: &Self) -> Result<RString, Error> {
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let mut wb = st
            .workbook
            .take()
            .ok_or_else(|| closed_err(ruby, "workbook already saved"))?;
        let buf = wb
            .save_to_buffer()
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
        Ok(ruby.str_from_slice(&buf))
    }
}
