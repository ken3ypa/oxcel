use std::cell::RefCell;
use std::fs::File;
use std::io::{BufReader, Cursor};

use calamine::{open_workbook_auto, open_workbook_auto_from_rs, Data, Range, Reader, Sheets};
use chrono::{Datelike, Timelike};
use magnus::{
    function, method, prelude::*, r_hash::ForEach, Error, Float, Integer, RArray, RHash, RString,
    Ruby, Value,
};
use rust_xlsxwriter::{Color, ExcelDateTime, Format, FormatAlign, FormatBorder, Url, Workbook};

enum WorkbookSource {
    File(Sheets<BufReader<File>>),
    Memory(Sheets<Cursor<Vec<u8>>>),
}

impl WorkbookSource {
    fn sheet_names(&self) -> Vec<String> {
        match self {
            WorkbookSource::File(s) => s.sheet_names().to_vec(),
            WorkbookSource::Memory(s) => s.sheet_names().to_vec(),
        }
    }

    fn worksheet_range(&mut self, name: &str) -> Result<Range<Data>, calamine::Error> {
        match self {
            WorkbookSource::File(s) => s.worksheet_range(name),
            WorkbookSource::Memory(s) => s.worksheet_range(name),
        }
    }
}

#[magnus::wrap(class = "Oxcel::NativeReader", free_immediately, size)]
struct NativeReader {
    source: RefCell<WorkbookSource>,
}

fn data_to_ruby(ruby: &Ruby, cell: &Data, coerce_integers: bool) -> Result<Value, Error> {
    match cell {
        Data::Empty => Ok(ruby.qnil().as_value()),
        Data::String(s) => Ok(ruby.str_new(s).as_value()),
        Data::Int(i) => Ok(ruby.integer_from_i64(*i).as_value()),
        Data::Float(f) => {
            if coerce_integers
                && f.is_finite()
                && f.fract() == 0.0
                && *f >= (i64::MIN as f64)
                && *f <= (i64::MAX as f64)
            {
                Ok(ruby.integer_from_i64(*f as i64).as_value())
            } else {
                Ok(ruby.float_from_f64(*f).as_value())
            }
        }
        Data::Bool(b) => Ok(if *b {
            ruby.qtrue().as_value()
        } else {
            ruby.qfalse().as_value()
        }),
        Data::DateTime(dt) => {
            if let Some(ndt) = dt.as_datetime() {
                let time_cls = ruby.class_time();
                let val: Value = time_cls.funcall(
                    "utc",
                    (
                        ndt.year(),
                        ndt.month(),
                        ndt.day(),
                        ndt.hour(),
                        ndt.minute(),
                        ndt.second(),
                    ),
                )?;
                Ok(val)
            } else {
                Ok(ruby.float_from_f64(dt.as_f64()).as_value())
            }
        }
        Data::DateTimeIso(s) | Data::DurationIso(s) => Ok(ruby.str_new(s).as_value()),
        Data::Error(e) => Ok(ruby.str_new(&format!("{e:?}")).as_value()),
    }
}

impl NativeReader {
    fn open(ruby: &Ruby, path: String) -> Result<Self, Error> {
        let sheets = open_workbook_auto(&path).map_err(|e| {
            Error::new(
                ruby.exception_runtime_error(),
                format!("Failed to open workbook {path:?}: {e}"),
            )
        })?;
        Ok(Self {
            source: RefCell::new(WorkbookSource::File(sheets)),
        })
    }

    fn open_bytes(ruby: &Ruby, bytes: RString) -> Result<Self, Error> {
        let data = unsafe { bytes.as_slice().to_vec() };
        let sheets = open_workbook_auto_from_rs(Cursor::new(data)).map_err(|e| {
            Error::new(
                ruby.exception_runtime_error(),
                format!("Failed to open workbook from bytes: {e}"),
            )
        })?;
        Ok(Self {
            source: RefCell::new(WorkbookSource::Memory(sheets)),
        })
    }

    fn sheet_names(&self) -> Vec<String> {
        self.source.borrow().sheet_names()
    }

    fn dimensions(ruby: &Ruby, rb_self: &Self, name: String) -> Result<(usize, usize), Error> {
        let range = rb_self
            .source
            .borrow_mut()
            .worksheet_range(&name)
            .map_err(|e| {
                Error::new(
                    ruby.exception_runtime_error(),
                    format!("Failed to read sheet {name:?}: {e}"),
                )
            })?;
        Ok((range.height(), range.width()))
    }

    fn read_sheet(
        ruby: &Ruby,
        rb_self: &Self,
        name: String,
        coerce_integers: bool,
    ) -> Result<RArray, Error> {
        let range = rb_self
            .source
            .borrow_mut()
            .worksheet_range(&name)
            .map_err(|e| {
                Error::new(
                    ruby.exception_runtime_error(),
                    format!("Failed to read sheet {name:?}: {e}"),
                )
            })?;

        let rows = ruby.ary_new_capa(range.height());
        for row in range.rows() {
            let rb_row = ruby.ary_new_capa(row.len());
            for cell in row {
                rb_row.push(data_to_ruby(ruby, cell, coerce_integers)?)?;
            }
            rows.push(rb_row)?;
        }
        Ok(rows)
    }

    fn each_row(
        ruby: &Ruby,
        rb_self: &Self,
        name: String,
        coerce_integers: bool,
    ) -> Result<Value, Error> {
        if !ruby.block_given() {
            return Err(Error::new(
                ruby.exception_arg_error(),
                "block is required for each_row",
            ));
        }

        let range = rb_self
            .source
            .borrow_mut()
            .worksheet_range(&name)
            .map_err(|e| {
                Error::new(
                    ruby.exception_runtime_error(),
                    format!("Failed to read sheet {name:?}: {e}"),
                )
            })?;

        for row in range.rows() {
            let rb_row = ruby.ary_new_capa(row.len());
            for cell in row {
                rb_row.push(data_to_ruby(ruby, cell, coerce_integers)?)?;
            }
            let _: Value = ruby.yield_value(rb_row)?;
        }
        Ok(ruby.qnil().as_value())
    }
}

struct WriterState {
    workbook: Option<Workbook>,
    formats: Vec<Format>,
    default_date_format: Format,
    default_datetime_format: Format,
    default_plain_format: Format,
}

#[magnus::wrap(class = "Oxcel::NativeWriter", free_immediately, size)]
struct NativeWriter {
    state: RefCell<WriterState>,
}

fn parse_color(ruby: &Ruby, hex: &str) -> Result<Color, Error> {
    let clean = hex.trim_start_matches('#');
    let rgb = u32::from_str_radix(clean, 16).map_err(|_| {
        Error::new(
            ruby.exception_arg_error(),
            format!("invalid hex color: {hex:?} (expected e.g. '#1F4E78')"),
        )
    })?;
    Ok(Color::RGB(rgb))
}

fn build_format(ruby: &Ruby, opts: RHash) -> Result<Format, Error> {
    let mut fmt = Some(Format::new());
    opts.foreach(|k: String, v: Value| {
        if v.is_nil() {
            return Ok(ForEach::Continue);
        }
        let current = fmt.take().unwrap();
        let next = match k.as_str() {
            "bold" => {
                if magnus::TryConvert::try_convert(v)? {
                    current.set_bold()
                } else {
                    current
                }
            }
            "italic" => {
                if magnus::TryConvert::try_convert(v)? {
                    current.set_italic()
                } else {
                    current
                }
            }
            "font_size" => {
                let sz: f64 = magnus::TryConvert::try_convert(v)?;
                current.set_font_size(sz)
            }
            "font_name" => {
                let name: String = magnus::TryConvert::try_convert(v)?;
                current.set_font_name(&name)
            }
            "font_color" => {
                let c: String = magnus::TryConvert::try_convert(v)?;
                current.set_font_color(parse_color(ruby, &c)?)
            }
            "bg_color" => {
                let c: String = magnus::TryConvert::try_convert(v)?;
                current.set_background_color(parse_color(ruby, &c)?)
            }
            "num_format" => {
                let nf: String = magnus::TryConvert::try_convert(v)?;
                current.set_num_format(&nf)
            }
            "align" => {
                let a: String = magnus::TryConvert::try_convert(v)?;
                let align = match a.as_str() {
                    "left" => FormatAlign::Left,
                    "center" => FormatAlign::Center,
                    "right" => FormatAlign::Right,
                    "justify" => FormatAlign::Justify,
                    "vcenter" => FormatAlign::VerticalCenter,
                    "top" => FormatAlign::Top,
                    "bottom" => FormatAlign::Bottom,
                    other => {
                        return Err(Error::new(
                            ruby.exception_arg_error(),
                            format!("unknown align: {other:?}"),
                        ));
                    }
                };
                current.set_align(align)
            }
            "border" => {
                let b: String = magnus::TryConvert::try_convert(v)?;
                let border = match b.as_str() {
                    "thin" => FormatBorder::Thin,
                    "medium" => FormatBorder::Medium,
                    "thick" => FormatBorder::Thick,
                    "dashed" => FormatBorder::Dashed,
                    "dotted" => FormatBorder::Dotted,
                    "double" => FormatBorder::Double,
                    other => {
                        return Err(Error::new(
                            ruby.exception_arg_error(),
                            format!("unknown border: {other:?}"),
                        ));
                    }
                };
                current.set_border(border)
            }
            "text_wrap" => {
                if magnus::TryConvert::try_convert(v)? {
                    current.set_text_wrap()
                } else {
                    current
                }
            }
            other => {
                return Err(Error::new(
                    ruby.exception_arg_error(),
                    format!("unknown format option: {other:?}"),
                ));
            }
        };
        fmt = Some(next);
        Ok(ForEach::Continue)
    })?;
    Ok(fmt.unwrap())
}

fn write_cell_value(
    ruby: &Ruby,
    ws: &mut rust_xlsxwriter::Worksheet,
    row: u32,
    col: u16,
    val: Value,
    fmt: Option<&Format>,
    default_date_fmt: &Format,
    default_datetime_fmt: &Format,
) -> Result<(), Error> {
    if val.is_nil() {
        if let Some(f) = fmt {
            ws.write_blank(row, col, f)
                .map_err(|e| Error::new(ruby.exception_runtime_error(), e.to_string()))?;
        }
        return Ok(());
    }

    if val.is_kind_of(ruby.class_true_class()) {
        match fmt {
            Some(f) => ws.write_boolean_with_format(row, col, true, f),
            None => ws.write_boolean(row, col, true),
        }
        .map_err(|e| Error::new(ruby.exception_runtime_error(), e.to_string()))?;
        return Ok(());
    }

    if val.is_kind_of(ruby.class_false_class()) {
        match fmt {
            Some(f) => ws.write_boolean_with_format(row, col, false, f),
            None => ws.write_boolean(row, col, false),
        }
        .map_err(|e| Error::new(ruby.exception_runtime_error(), e.to_string()))?;
        return Ok(());
    }

    if let Some(int_val) = Integer::from_value(val) {
        let num = match int_val.to_i64() {
            Ok(i) => i as f64,
            Err(_) => val.funcall("to_f", ())?,
        };
        match fmt {
            Some(f) => ws.write_number_with_format(row, col, num, f),
            None => ws.write_number(row, col, num),
        }
        .map_err(|e| Error::new(ruby.exception_runtime_error(), e.to_string()))?;
        return Ok(());
    }

    if let Some(flt_val) = Float::from_value(val) {
        let num = flt_val.to_f64();
        match fmt {
            Some(f) => ws.write_number_with_format(row, col, num, f),
            None => ws.write_number(row, col, num),
        }
        .map_err(|e| Error::new(ruby.exception_runtime_error(), e.to_string()))?;
        return Ok(());
    }

    if let Some(str_val) = RString::from_value(val) {
        let s = unsafe { str_val.as_str()? };
        match fmt {
            Some(f) => ws.write_string_with_format(row, col, s, f),
            None => ws.write_string(row, col, s),
        }
        .map_err(|e| Error::new(ruby.exception_runtime_error(), e.to_string()))?;
        return Ok(());
    }

    // Native Ruby Time
    if val.is_kind_of(ruby.class_time()) {
        let y: u16 = val.funcall("year", ())?;
        let m: u8 = val.funcall("month", ())?;
        let d: u8 = val.funcall("day", ())?;
        let h: u16 = val.funcall("hour", ())?;
        let min: u8 = val.funcall("min", ())?;
        let sec: u8 = val.funcall("sec", ())?;
        let dt = ExcelDateTime::from_ymd(y, m, d)
            .and_then(|dt| dt.and_hms(h, min, sec))
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        let use_fmt = fmt.unwrap_or(default_datetime_fmt);
        ws.write_datetime_with_format(row, col, &dt, use_fmt)
            .map_err(|e| Error::new(ruby.exception_runtime_error(), e.to_string()))?;
        return Ok(());
    }

    // Formula wrapper (Oxcel::Formula)
    if val.respond_to("_oxcel_formula", false)? {
        let formula: String = val.funcall("_oxcel_formula", ())?;
        match fmt {
            Some(f) => ws.write_formula_with_format(row, col, formula.as_str(), f),
            None => ws.write_formula(row, col, formula.as_str()),
        }
        .map_err(|e| Error::new(ruby.exception_runtime_error(), e.to_string()))?;
        return Ok(());
    }

    // Hyperlink wrapper (Oxcel::Hyperlink)
    if val.respond_to("_oxcel_url", false)? {
        let url_str: String = val.funcall("_oxcel_url", ())?;
        let text_opt: Option<String> = val.funcall("_oxcel_text", ())?;
        let mut link = Url::new(&url_str);
        if let Some(ref t) = text_opt {
            link = link.set_text(t);
        }
        match fmt {
            Some(f) => ws.write_url_with_format(row, col, link, f),
            None => ws.write_url(row, col, link),
        }
        .map_err(|e| Error::new(ruby.exception_runtime_error(), e.to_string()))?;
        return Ok(());
    }

    // Ruby Date / DateTime (without hard-requiring stdlib Date at Rust compile time)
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
            let dt = ExcelDateTime::from_ymd(y, m, d)
                .and_then(|dt| dt.and_hms(h, min, sec))
                .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
            let use_fmt = fmt.unwrap_or(default_datetime_fmt);
            ws.write_datetime_with_format(row, col, &dt, use_fmt)
                .map_err(|e| Error::new(ruby.exception_runtime_error(), e.to_string()))?;
        } else {
            let dt = ExcelDateTime::from_ymd(y, m, d)
                .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
            let use_fmt = fmt.unwrap_or(default_date_fmt);
            ws.write_datetime_with_format(row, col, &dt, use_fmt)
                .map_err(|e| Error::new(ruby.exception_runtime_error(), e.to_string()))?;
        }
        return Ok(());
    }

    // Fallback: BigDecimal / Numeric -> float, anything else -> to_s
    if val.is_kind_of(ruby.class_numeric()) {
        let num: f64 = val.funcall("to_f", ())?;
        match fmt {
            Some(f) => ws.write_number_with_format(row, col, num, f),
            None => ws.write_number(row, col, num),
        }
        .map_err(|e| Error::new(ruby.exception_runtime_error(), e.to_string()))?;
        return Ok(());
    }

    let s: String = val.funcall("to_s", ())?;
    match fmt {
        Some(f) => ws.write_string_with_format(row, col, &s, f),
        None => ws.write_string(row, col, &s),
    }
    .map_err(|e| Error::new(ruby.exception_runtime_error(), e.to_string()))?;
    Ok(())
}

impl NativeWriter {
    fn new() -> Self {
        Self {
            state: RefCell::new(WriterState {
                workbook: Some(Workbook::new()),
                formats: Vec::new(),
                default_date_format: Format::new().set_num_format("yyyy-mm-dd"),
                default_datetime_format: Format::new().set_num_format("yyyy-mm-dd hh:mm:ss"),
                default_plain_format: Format::new(),
            }),
        }
    }

    fn add_format(ruby: &Ruby, rb_self: &Self, opts: RHash) -> Result<usize, Error> {
        let fmt = build_format(ruby, opts)?;
        let mut st = rb_self.state.borrow_mut();
        let id = st.formats.len();
        st.formats.push(fmt);
        Ok(id)
    }

    fn add_sheet(
        ruby: &Ruby,
        rb_self: &Self,
        name: String,
        constant_memory: bool,
    ) -> Result<usize, Error> {
        let mut st = rb_self.state.borrow_mut();
        let wb = st
            .workbook
            .as_mut()
            .ok_or_else(|| Error::new(ruby.exception_runtime_error(), "workbook already closed"))?;
        let idx = wb.worksheets().len();
        let ws = if constant_memory {
            wb.add_worksheet_with_constant_memory()
                .map_err(|e| Error::new(ruby.exception_runtime_error(), e.to_string()))?
        } else {
            wb.add_worksheet()
        };
        ws.set_name(&name)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        Ok(idx)
    }

    fn write_row(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        row_idx: u32,
        values: RArray,
        format_id: Option<usize>,
        col_format_ids: Option<RArray>,
    ) -> Result<(), Error> {
        let mut st = rb_self.state.borrow_mut();
        let WriterState {
            workbook,
            formats,
            default_date_format,
            default_datetime_format,
            ..
        } = &mut *st;
        let wb = workbook
            .as_mut()
            .ok_or_else(|| Error::new(ruby.exception_runtime_error(), "workbook already closed"))?;
        let row_fmt = match format_id {
            Some(id) => Some(formats.get(id).ok_or_else(|| {
                Error::new(ruby.exception_arg_error(), format!("invalid format_id: {id}"))
            })?),
            None => None,
        };
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;

        for (col_idx, raw_val) in values.into_iter().enumerate() {
            let mut val = raw_val;
            let mut cell_fmt = row_fmt;

            // Optional per-column style array override
            if let Some(ref cf_arr) = col_format_ids {
                if let Ok(cf_val) = cf_arr.entry::<Value>(col_idx as isize) {
                    if !cf_val.is_nil() {
                        let id: usize = magnus::TryConvert::try_convert(cf_val)?;
                        cell_fmt = Some(formats.get(id).ok_or_else(|| {
                            Error::new(ruby.exception_arg_error(), format!("invalid format_id: {id}"))
                        })?);
                    }
                }
            }

            // Optional Oxcel::Cell inline override (responds to :_oxcel_cell_value)
            if val.respond_to("_oxcel_cell_value", false)? {
                let inner_val: Value = val.funcall("_oxcel_cell_value", ())?;
                let inner_fmt_id: Option<usize> = val.funcall("_oxcel_cell_style_id", ())?;
                val = inner_val;
                if let Some(id) = inner_fmt_id {
                    cell_fmt = Some(formats.get(id).ok_or_else(|| {
                        Error::new(ruby.exception_arg_error(), format!("invalid format_id: {id}"))
                    })?);
                }
            }

            write_cell_value(
                ruby,
                ws,
                row_idx,
                col_idx as u16,
                val,
                cell_fmt,
                default_date_format,
                default_datetime_format,
            )?;
        }
        Ok(())
    }

    fn write_cell(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        row_idx: u32,
        col_idx: u16,
        val: Value,
        format_id: Option<usize>,
    ) -> Result<(), Error> {
        let mut st = rb_self.state.borrow_mut();
        let WriterState {
            workbook,
            formats,
            default_date_format,
            default_datetime_format,
            ..
        } = &mut *st;
        let wb = workbook
            .as_mut()
            .ok_or_else(|| Error::new(ruby.exception_runtime_error(), "workbook already closed"))?;
        let fmt = match format_id {
            Some(id) => Some(formats.get(id).ok_or_else(|| {
                Error::new(ruby.exception_arg_error(), format!("invalid format_id: {id}"))
            })?),
            None => None,
        };
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        write_cell_value(
            ruby,
            ws,
            row_idx,
            col_idx,
            val,
            fmt,
            default_date_format,
            default_datetime_format,
        )
    }

    fn merge_range(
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
        let mut st = rb_self.state.borrow_mut();
        let WriterState {
            workbook,
            formats,
            default_plain_format,
            ..
        } = &mut *st;
        let wb = workbook
            .as_mut()
            .ok_or_else(|| Error::new(ruby.exception_runtime_error(), "workbook already closed"))?;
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
            .map_err(|e| Error::new(ruby.exception_runtime_error(), e.to_string()))?;
        Ok(())
    }

    fn autofilter(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        first_row: u32,
        first_col: u16,
        last_row: u32,
        last_col: u16,
    ) -> Result<(), Error> {
        let mut st = rb_self.state.borrow_mut();
        let wb = st
            .workbook
            .as_mut()
            .ok_or_else(|| Error::new(ruby.exception_runtime_error(), "workbook already closed"))?;
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        ws.autofilter(first_row, first_col, last_row, last_col)
            .map_err(|e| Error::new(ruby.exception_runtime_error(), e.to_string()))?;
        Ok(())
    }

    fn set_column_width(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        col: u16,
        width: f64,
    ) -> Result<(), Error> {
        let mut st = rb_self.state.borrow_mut();
        let wb = st
            .workbook
            .as_mut()
            .ok_or_else(|| Error::new(ruby.exception_runtime_error(), "workbook already closed"))?;
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        ws.set_column_width(col, width)
            .map_err(|e| Error::new(ruby.exception_runtime_error(), e.to_string()))?;
        Ok(())
    }

    fn set_row_height(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        row: u32,
        height: f64,
    ) -> Result<(), Error> {
        let mut st = rb_self.state.borrow_mut();
        let wb = st
            .workbook
            .as_mut()
            .ok_or_else(|| Error::new(ruby.exception_runtime_error(), "workbook already closed"))?;
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        ws.set_row_height(row, height)
            .map_err(|e| Error::new(ruby.exception_runtime_error(), e.to_string()))?;
        Ok(())
    }

    fn set_freeze_panes(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        row: u32,
        col: u16,
    ) -> Result<(), Error> {
        let mut st = rb_self.state.borrow_mut();
        let wb = st
            .workbook
            .as_mut()
            .ok_or_else(|| Error::new(ruby.exception_runtime_error(), "workbook already closed"))?;
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        ws.set_freeze_panes(row, col)
            .map_err(|e| Error::new(ruby.exception_runtime_error(), e.to_string()))?;
        Ok(())
    }

    fn autofit(ruby: &Ruby, rb_self: &Self, sheet_idx: usize) -> Result<(), Error> {
        let mut st = rb_self.state.borrow_mut();
        let wb = st
            .workbook
            .as_mut()
            .ok_or_else(|| Error::new(ruby.exception_runtime_error(), "workbook already closed"))?;
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        ws.autofit();
        Ok(())
    }

    fn save(ruby: &Ruby, rb_self: &Self, path: String) -> Result<(), Error> {
        let mut st = rb_self.state.borrow_mut();
        let mut wb = st
            .workbook
            .take()
            .ok_or_else(|| Error::new(ruby.exception_runtime_error(), "workbook already saved"))?;
        wb.save(&path)
            .map_err(|e| Error::new(ruby.exception_runtime_error(), e.to_string()))?;
        Ok(())
    }

    fn to_bytes(ruby: &Ruby, rb_self: &Self) -> Result<RString, Error> {
        let mut st = rb_self.state.borrow_mut();
        let mut wb = st
            .workbook
            .take()
            .ok_or_else(|| Error::new(ruby.exception_runtime_error(), "workbook already saved"))?;
        let buf = wb
            .save_to_buffer()
            .map_err(|e| Error::new(ruby.exception_runtime_error(), e.to_string()))?;
        Ok(ruby.str_from_slice(&buf))
    }
}

#[magnus::init]
fn init(ruby: &Ruby) -> Result<(), Error> {
    let module = ruby.define_module("Oxcel")?;

    let reader_cls = module.define_class("NativeReader", ruby.class_object())?;
    reader_cls.define_singleton_method("open", function!(NativeReader::open, 1))?;
    reader_cls.define_singleton_method("open_bytes", function!(NativeReader::open_bytes, 1))?;
    reader_cls.define_method("sheet_names", method!(NativeReader::sheet_names, 0))?;
    reader_cls.define_method("dimensions", method!(NativeReader::dimensions, 1))?;
    reader_cls.define_method("read_sheet", method!(NativeReader::read_sheet, 2))?;
    reader_cls.define_method("each_row", method!(NativeReader::each_row, 2))?;

    let writer_cls = module.define_class("NativeWriter", ruby.class_object())?;
    writer_cls.define_singleton_method("new", function!(NativeWriter::new, 0))?;
    writer_cls.define_method("add_format", method!(NativeWriter::add_format, 1))?;
    writer_cls.define_method("add_sheet", method!(NativeWriter::add_sheet, 2))?;
    writer_cls.define_method("write_row", method!(NativeWriter::write_row, 5))?;
    writer_cls.define_method("write_cell", method!(NativeWriter::write_cell, 5))?;
    writer_cls.define_method("merge_range", method!(NativeWriter::merge_range, 7))?;
    writer_cls.define_method("autofilter", method!(NativeWriter::autofilter, 5))?;
    writer_cls.define_method(
        "set_column_width",
        method!(NativeWriter::set_column_width, 3),
    )?;
    writer_cls.define_method("set_row_height", method!(NativeWriter::set_row_height, 3))?;
    writer_cls.define_method(
        "set_freeze_panes",
        method!(NativeWriter::set_freeze_panes, 3),
    )?;
    writer_cls.define_method("autofit", method!(NativeWriter::autofit, 1))?;
    writer_cls.define_method("save", method!(NativeWriter::save, 1))?;
    writer_cls.define_method("to_bytes", method!(NativeWriter::to_bytes, 0))?;

    Ok(())
}
