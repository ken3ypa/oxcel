use std::cell::RefCell;
use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek};

use calamine::{
    open_workbook_auto, open_workbook_auto_from_rs, open_workbook_from_rs, Data, DataRef,
    ExcelDateTime, Ods, Range, Reader, SheetType, SheetVisible, Sheets, Xls, Xlsb, Xlsx,
};
use chrono::{Datelike, Timelike};
use magnus::{
    function, method, prelude::*, r_hash::ForEach, Error, ExceptionClass, Float, Integer, RArray,
    RHash, RString, Ruby, Value,
};
use rust_xlsxwriter::{
    Color, DataValidation, ExcelDateTime as WriteDateTime, Format, FormatAlign, FormatBorder,
    FormatUnderline, Note, Url, Workbook,
};

const EXCEL_MAX_COL: usize = 16_383; // Column XFD (16,384 columns, 0-indexed)

fn oxcel_error_class(ruby: &Ruby, name: &str) -> ExceptionClass {
    ruby.class_object()
        .const_get::<_, magnus::RModule>("Oxcel")
        .and_then(|m| m.const_get::<_, ExceptionClass>(name))
        .unwrap_or_else(|_| ruby.exception_runtime_error())
}

fn oxcel_err(ruby: &Ruby, msg: impl Into<String>) -> Error {
    Error::new(oxcel_error_class(ruby, "Error"), msg.into())
}

fn file_err(ruby: &Ruby, msg: impl Into<String>) -> Error {
    Error::new(oxcel_error_class(ruby, "FileError"), msg.into())
}

fn closed_err(ruby: &Ruby, msg: impl Into<String>) -> Error {
    Error::new(oxcel_error_class(ruby, "ClosedWorkbookError"), msg.into())
}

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

    fn sheets_metadata(&self) -> &[calamine::Sheet] {
        match self {
            WorkbookSource::File(s) => s.sheets_metadata(),
            WorkbookSource::Memory(s) => s.sheets_metadata(),
        }
    }

    fn worksheet_range(&mut self, name: &str) -> Result<Range<Data>, calamine::Error> {
        match self {
            WorkbookSource::File(s) => s.worksheet_range(name),
            WorkbookSource::Memory(s) => s.worksheet_range(name),
        }
    }

    fn worksheet_formula(&mut self, name: &str) -> Result<Range<String>, calamine::Error> {
        match self {
            WorkbookSource::File(s) => s.worksheet_formula(name),
            WorkbookSource::Memory(s) => s.worksheet_formula(name),
        }
    }
}

#[magnus::wrap(class = "Oxcel::NativeReader", free_immediately, size)]
struct NativeReader {
    cached_sheet_names: Vec<String>,
    source: RefCell<WorkbookSource>,
}

fn excel_datetime_to_ruby(ruby: &Ruby, dt: &ExcelDateTime) -> Result<Value, Error> {
    if let Some(ndt) = dt.as_datetime() {
        let is_pure_date = dt.as_f64().fract() == 0.0
            && ndt.hour() == 0
            && ndt.minute() == 0
            && ndt.second() == 0
            && ndt.nanosecond() == 0;

        if is_pure_date {
            if let Ok(date_cls) = ruby.class_object().const_get::<_, Value>("Date") {
                return date_cls.funcall("new", (ndt.year(), ndt.month(), ndt.day()));
            }
        }
        let time_cls = ruby.class_time();
        time_cls.funcall(
            "utc",
            (
                ndt.year(),
                ndt.month(),
                ndt.day(),
                ndt.hour(),
                ndt.minute(),
                ndt.second(),
            ),
        )
    } else {
        Ok(ruby.float_from_f64(dt.as_f64()).as_value())
    }
}

fn float_to_ruby(ruby: &Ruby, f: f64, coerce_integers: bool) -> Value {
    if coerce_integers
        && f.is_finite()
        && f.fract() == 0.0
        && f >= (i64::MIN as f64)
        && f <= (i64::MAX as f64)
    {
        ruby.integer_from_i64(f as i64).as_value()
    } else {
        ruby.float_from_f64(f).as_value()
    }
}

fn data_to_ruby(ruby: &Ruby, cell: &Data, coerce_integers: bool) -> Result<Value, Error> {
    match cell {
        Data::Empty => Ok(ruby.qnil().as_value()),
        Data::String(s) => Ok(ruby.str_new(s).as_value()),
        Data::Int(i) => Ok(ruby.integer_from_i64(*i).as_value()),
        Data::Float(f) => Ok(float_to_ruby(ruby, *f, coerce_integers)),
        Data::Bool(b) => Ok(if *b {
            ruby.qtrue().as_value()
        } else {
            ruby.qfalse().as_value()
        }),
        Data::DateTime(dt) => excel_datetime_to_ruby(ruby, dt),
        Data::DateTimeIso(s) | Data::DurationIso(s) => Ok(ruby.str_new(s).as_value()),
        Data::Error(e) => Ok(ruby.str_new(&format!("{e:?}")).as_value()),
    }
}

fn data_ref_to_ruby(ruby: &Ruby, cell: &DataRef<'_>, coerce_integers: bool) -> Result<Value, Error> {
    match cell {
        DataRef::Empty => Ok(ruby.qnil().as_value()),
        DataRef::String(s) => Ok(ruby.str_new(s).as_value()),
        DataRef::SharedString(s) => Ok(ruby.str_new(s).as_value()),
        DataRef::Int(i) => Ok(ruby.integer_from_i64(*i).as_value()),
        DataRef::Float(f) => Ok(float_to_ruby(ruby, *f, coerce_integers)),
        DataRef::Bool(b) => Ok(if *b {
            ruby.qtrue().as_value()
        } else {
            ruby.qfalse().as_value()
        }),
        DataRef::DateTime(dt) => excel_datetime_to_ruby(ruby, dt),
        DataRef::DateTimeIso(s) | DataRef::DurationIso(s) => Ok(ruby.str_new(s).as_value()),
        DataRef::Error(e) => Ok(ruby.str_new(&format!("{e:?}")).as_value()),
    }
}

/// True O(1) memory, GC-safe streaming row iterator for `.xlsx` using calamine's XlsxCellReader.
/// All Ruby Values are stored directly into GC-managed `RArray` instances (never in an unmarked
/// Rust heap `Vec<Value>`), ensuring safety under Ruby GC compaction and `GC.stress = true`.
fn stream_xlsx_rows<RS: Read + Seek>(
    ruby: &Ruby,
    xlsx: &mut Xlsx<RS>,
    name: &str,
    coerce_integers: bool,
    skip_empty: bool,
) -> Result<(), Error> {
    let mut reader = xlsx
        .worksheet_cells_reader(name)
        .map_err(|e| oxcel_err(ruby, format!("Failed to stream sheet {name:?}: {e}")))?;

    let dims = reader.dimensions();
    let start_col = dims.start.1;
    let mut max_cols = if dims.end.1 >= dims.start.1 {
        (dims.end.1 - dims.start.1 + 1) as usize
    } else {
        0
    };

    let mut current_row_idx: Option<u32> = None;
    let mut current_row: Option<RArray> = None;
    let mut current_row_has_non_nil = false;

    while let Some(cell) = reader
        .next_cell()
        .map_err(|e| oxcel_err(ruby, format!("Failed reading cell in sheet {name:?}: {e}")))?
    {
        let (r, c) = cell.get_position();
        let val = data_ref_to_ruby(ruby, cell.get_value(), coerce_integers)?;

        match current_row_idx {
            None => {
                current_row_idx = Some(r);
                current_row = Some(ruby.ary_new_capa(max_cols));
                current_row_has_non_nil = false;
            }
            Some(prev_r) if r != prev_r => {
                if let Some(rb_row) = current_row.take() {
                    if !skip_empty || current_row_has_non_nil {
                        let _: Value = ruby.yield_value(rb_row)?;
                    }
                }

                if !skip_empty && r > prev_r + 1 {
                    for _ in (prev_r + 1)..r {
                        let blank = ruby.ary_new_capa(max_cols);
                        for _ in 0..max_cols {
                            blank.push(ruby.qnil())?;
                        }
                        let _: Value = ruby.yield_value(blank)?;
                    }
                }

                current_row_idx = Some(r);
                current_row = Some(ruby.ary_new_capa(max_cols));
                current_row_has_non_nil = false;
            }
            _ => {}
        }

        let rel_col = c.saturating_sub(start_col) as usize;
        if rel_col + 1 > max_cols {
            max_cols = rel_col + 1;
        }
        if !val.is_nil() {
            current_row_has_non_nil = true;
        }
        if let Some(ref rb_row) = current_row {
            rb_row.store(rel_col as isize, val)?;
        }
    }

    if let Some(rb_row) = current_row.take() {
        if !skip_empty || current_row_has_non_nil {
            let _: Value = ruby.yield_value(rb_row)?;
        }
    }

    Ok(())
}

fn open_typed_rs<RS: Read + Seek>(
    ruby: &Ruby,
    data: RS,
    fmt: &str,
) -> Result<Sheets<RS>, Error> {
    let result = match fmt {
        "xlsx" | "xlsm" => open_workbook_from_rs::<Xlsx<RS>, RS>(data)
            .map(Sheets::Xlsx)
            .map_err(calamine::Error::Xlsx),
        "xls" => open_workbook_from_rs::<Xls<RS>, RS>(data)
            .map(Sheets::Xls)
            .map_err(calamine::Error::Xls),
        "xlsb" => open_workbook_from_rs::<Xlsb<RS>, RS>(data)
            .map(Sheets::Xlsb)
            .map_err(calamine::Error::Xlsb),
        "ods" => open_workbook_from_rs::<Ods<RS>, RS>(data)
            .map(Sheets::Ods)
            .map_err(calamine::Error::Ods),
        other => {
            return Err(Error::new(
                ruby.exception_arg_error(),
                format!("unsupported format: {other:?} (expected :xlsx, :xlsm, :xlsb, :xls, :ods)"),
            ));
        }
    };
    result.map_err(|e| file_err(ruby, format!("Failed to open workbook: {e}")))
}

impl NativeReader {
    fn from_source(source: WorkbookSource) -> Self {
        let cached_sheet_names = source.sheet_names();
        Self {
            cached_sheet_names,
            source: RefCell::new(source),
        }
    }

    fn open(ruby: &Ruby, path: String, format: Option<String>) -> Result<Self, Error> {
        // Disk-backed O(1) memory path when explicit format is provided (no whole-file RAM copy!)
        if let Some(fmt) = format {
            let file = File::open(&path)
                .map_err(|e| file_err(ruby, format!("Failed to open file {path:?}: {e}")))?;
            let sheets = open_typed_rs(ruby, BufReader::new(file), &fmt)?;
            return Ok(Self::from_source(WorkbookSource::File(sheets)));
        }

        // Try extension-based disk-backed open first; fall back to magic-byte inspection for extensionless Tempfiles.
        match open_workbook_auto(&path) {
            Ok(sheets) => Ok(Self::from_source(WorkbookSource::File(sheets))),
            Err(first_err) => {
                if let Ok(mut file) = File::open(&path) {
                    let mut magic = [0u8; 8];
                    if file.read(&mut magic).is_ok() {
                        // Detect ZIP-based (.xlsx/.xlsm/.xlsb/.ods) vs OLE2 (.xls) via magic bytes while staying disk-backed
                        let guessed = if magic.starts_with(b"PK\x03\x04") {
                            Some("xlsx")
                        } else if magic.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
                            Some("xls")
                        } else {
                            None
                        };
                        if let Some(fmt) = guessed {
                            if let Ok(f2) = File::open(&path) {
                                if let Ok(sheets) = open_typed_rs(ruby, BufReader::new(f2), fmt) {
                                    return Ok(Self::from_source(WorkbookSource::File(sheets)));
                                }
                            }
                        }
                        // Final fallback: calamine auto-detection from bytes (handles .xlsb / .ods ZIP containers)
                        let mut bytes = Vec::new();
                        if let Ok(mut f3) = File::open(&path) {
                            if f3.read_to_end(&mut bytes).is_ok() {
                                if let Ok(sheets) = open_workbook_auto_from_rs(Cursor::new(bytes)) {
                                    return Ok(Self::from_source(WorkbookSource::Memory(sheets)));
                                }
                            }
                        }
                    }
                }
                Err(file_err(
                    ruby,
                    format!("Failed to open workbook {path:?}: {first_err}"),
                ))
            }
        }
    }

    fn open_bytes(ruby: &Ruby, bytes: RString, format: Option<String>) -> Result<Self, Error> {
        let data = unsafe { bytes.as_slice().to_vec() };
        let sheets = match format {
            Some(fmt) => open_typed_rs(ruby, Cursor::new(data), &fmt)?,
            None => open_workbook_auto_from_rs(Cursor::new(data))
                .map_err(|e| file_err(ruby, format!("Failed to open workbook from bytes: {e}")))?,
        };
        Ok(Self::from_source(WorkbookSource::Memory(sheets)))
    }

    fn sheet_names(&self) -> Vec<String> {
        self.cached_sheet_names.clone()
    }

    fn sheets_metadata(ruby: &Ruby, rb_self: &Self) -> Result<RArray, Error> {
        let src = rb_self.source.try_borrow().map_err(|_| {
            oxcel_err(
                ruby,
                "reader is currently streaming; cannot call sheets_metadata re-entrantly",
            )
        })?;
        let meta = src.sheets_metadata();
        let out = ruby.ary_new_capa(meta.len());
        for s in meta {
            let h = ruby.hash_new();
            h.aset(ruby.to_symbol("name"), s.name.as_str())?;
            let vis = match s.visible {
                SheetVisible::Visible => "visible",
                SheetVisible::Hidden => "hidden",
                SheetVisible::VeryHidden => "very_hidden",
            };
            h.aset(ruby.to_symbol("visibility"), ruby.to_symbol(vis))?;
            let typ = match s.typ {
                SheetType::WorkSheet => "worksheet",
                SheetType::DialogSheet => "dialog_sheet",
                SheetType::MacroSheet => "macro_sheet",
                SheetType::ChartSheet => "chart_sheet",
                SheetType::Vba => "vba",
            };
            h.aset(ruby.to_symbol("type"), ruby.to_symbol(typ))?;
            out.push(h)?;
        }
        Ok(out)
    }

    fn dimensions(ruby: &Ruby, rb_self: &Self, name: String) -> Result<(usize, usize), Error> {
        let mut src = rb_self.source.try_borrow_mut().map_err(|_| {
            oxcel_err(
                ruby,
                "reader is currently streaming; open a separate Oxcel::Reader for nested reads",
            )
        })?;
        let range = src
            .worksheet_range(&name)
            .map_err(|e| oxcel_err(ruby, format!("Failed to read sheet {name:?}: {e}")))?;
        Ok((range.height(), range.width()))
    }

    fn merged_regions(ruby: &Ruby, rb_self: &Self, name: String) -> Result<RArray, Error> {
        let mut src = rb_self.source.try_borrow_mut().map_err(|_| {
            oxcel_err(
                ruby,
                "reader is currently streaming; open a separate Oxcel::Reader for nested reads",
            )
        })?;
        let dims = match &mut *src {
            WorkbookSource::File(Sheets::Xlsx(x)) => x
                .merge_cells_by_sheet_name(&name)
                .map_err(|e| oxcel_err(ruby, format!("Failed to read merged cells in {name:?}: {e}")))?,
            WorkbookSource::Memory(Sheets::Xlsx(x)) => x
                .merge_cells_by_sheet_name(&name)
                .map_err(|e| oxcel_err(ruby, format!("Failed to read merged cells in {name:?}: {e}")))?,
            _ => Vec::new(),
        };
        let out = ruby.ary_new_capa(dims.len());
        for d in dims {
            let tuple = ruby.ary_new_capa(4);
            tuple.push(d.start.0)?;
            tuple.push(d.start.1)?;
            tuple.push(d.end.0)?;
            tuple.push(d.end.1)?;
            out.push(tuple)?;
        }
        Ok(out)
    }

    fn formulas(ruby: &Ruby, rb_self: &Self, name: String) -> Result<RHash, Error> {
        let mut src = rb_self.source.try_borrow_mut().map_err(|_| {
            oxcel_err(
                ruby,
                "reader is currently streaming; open a separate Oxcel::Reader for nested reads",
            )
        })?;
        let range = src
            .worksheet_formula(&name)
            .map_err(|e| oxcel_err(ruby, format!("Failed to read formulas in {name:?}: {e}")))?;
        let (start_r, start_c) = range.start().unwrap_or((0, 0));
        let out = ruby.hash_new();
        for (r, c, formula) in range.used_cells() {
            if !formula.is_empty() {
                let coord = ruby.ary_new_capa(2);
                coord.push(start_r as usize + r)?;
                coord.push(start_c as usize + c)?;
                out.aset(coord, ruby.str_new(formula))?;
            }
        }
        Ok(out)
    }

    fn read_sheet(
        ruby: &Ruby,
        rb_self: &Self,
        name: String,
        coerce_integers: bool,
    ) -> Result<RArray, Error> {
        let mut src = rb_self.source.try_borrow_mut().map_err(|_| {
            oxcel_err(
                ruby,
                "reader is currently streaming; open a separate Oxcel::Reader for nested reads",
            )
        })?;
        let range = src
            .worksheet_range(&name)
            .map_err(|e| oxcel_err(ruby, format!("Failed to read sheet {name:?}: {e}")))?;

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
        skip_empty: bool,
    ) -> Result<Value, Error> {
        if !ruby.block_given() {
            return Err(Error::new(
                ruby.exception_arg_error(),
                "block is required for each_row",
            ));
        }

        let mut src = rb_self.source.try_borrow_mut().map_err(|_| {
            oxcel_err(
                ruby,
                "reader is currently streaming; open a separate Oxcel::Reader for nested reads",
            )
        })?;

        match &mut *src {
            WorkbookSource::File(Sheets::Xlsx(xlsx)) => {
                stream_xlsx_rows(ruby, xlsx, &name, coerce_integers, skip_empty)?;
                return Ok(ruby.qnil().as_value());
            }
            WorkbookSource::Memory(Sheets::Xlsx(xlsx)) => {
                stream_xlsx_rows(ruby, xlsx, &name, coerce_integers, skip_empty)?;
                return Ok(ruby.qnil().as_value());
            }
            _ => {}
        }

        let range = src
            .worksheet_range(&name)
            .map_err(|e| oxcel_err(ruby, format!("Failed to read sheet {name:?}: {e}")))?;

        for row in range.rows() {
            if skip_empty && row.iter().all(|c| matches!(c, Data::Empty)) {
                continue;
            }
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
    let expanded: String;
    let hex6 = match clean.len() {
        6 => clean,
        3 => {
            let mut chars = clean.chars();
            let (r, g, b) = (
                chars.next().unwrap(),
                chars.next().unwrap(),
                chars.next().unwrap(),
            );
            expanded = format!("{r}{r}{g}{g}{b}{b}");
            expanded.as_str()
        }
        _ => {
            return Err(Error::new(
                ruby.exception_arg_error(),
                format!("invalid hex color: {hex:?} (expected 6-digit '#RRGGBB' or 3-digit '#RGB')"),
            ));
        }
    };
    let rgb = u32::from_str_radix(hex6, 16).map_err(|_| {
        Error::new(
            ruby.exception_arg_error(),
            format!("invalid hex color: {hex:?} (expected 6-digit '#RRGGBB' or 3-digit '#RGB')"),
        )
    })?;
    Ok(Color::RGB(rgb))
}

fn parse_border(ruby: &Ruby, b: &str) -> Result<FormatBorder, Error> {
    match b {
        "thin" => Ok(FormatBorder::Thin),
        "medium" => Ok(FormatBorder::Medium),
        "thick" => Ok(FormatBorder::Thick),
        "dashed" => Ok(FormatBorder::Dashed),
        "dotted" => Ok(FormatBorder::Dotted),
        "double" => Ok(FormatBorder::Double),
        "hair" => Ok(FormatBorder::Hair),
        other => Err(Error::new(
            ruby.exception_arg_error(),
            format!("unknown border: {other:?}"),
        )),
    }
}

fn parse_align(ruby: &Ruby, a: &str) -> Result<FormatAlign, Error> {
    match a {
        "left" => Ok(FormatAlign::Left),
        "center" => Ok(FormatAlign::Center),
        "right" => Ok(FormatAlign::Right),
        "justify" => Ok(FormatAlign::Justify),
        "fill" => Ok(FormatAlign::Fill),
        "vcenter" | "middle" => Ok(FormatAlign::VerticalCenter),
        "top" => Ok(FormatAlign::Top),
        "bottom" => Ok(FormatAlign::Bottom),
        other => Err(Error::new(
            ruby.exception_arg_error(),
            format!("unknown align: {other:?}"),
        )),
    }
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
            "strikethrough" => {
                if magnus::TryConvert::try_convert(v)? {
                    current.set_font_strikethrough()
                } else {
                    current
                }
            }
            "underline" => {
                if v.is_kind_of(ruby.class_true_class()) {
                    current.set_underline(FormatUnderline::Single)
                } else if v.is_kind_of(ruby.class_false_class()) {
                    current
                } else {
                    let u: String = magnus::TryConvert::try_convert(v)?;
                    let ul = match u.as_str() {
                        "single" => FormatUnderline::Single,
                        "double" => FormatUnderline::Double,
                        "single_accounting" => FormatUnderline::SingleAccounting,
                        "double_accounting" => FormatUnderline::DoubleAccounting,
                        other => {
                            return Err(Error::new(
                                ruby.exception_arg_error(),
                                format!("unknown underline: {other:?}"),
                            ));
                        }
                    };
                    current.set_underline(ul)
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
            "num_format" | "format" => {
                let nf: String = magnus::TryConvert::try_convert(v)?;
                current.set_num_format(&nf)
            }
            "align" | "valign" => {
                let a: String = magnus::TryConvert::try_convert(v)?;
                current.set_align(parse_align(ruby, &a)?)
            }
            "border" => {
                let b: String = magnus::TryConvert::try_convert(v)?;
                current.set_border(parse_border(ruby, &b)?)
            }
            "border_top" => {
                let b: String = magnus::TryConvert::try_convert(v)?;
                current.set_border_top(parse_border(ruby, &b)?)
            }
            "border_bottom" => {
                let b: String = magnus::TryConvert::try_convert(v)?;
                current.set_border_bottom(parse_border(ruby, &b)?)
            }
            "border_left" => {
                let b: String = magnus::TryConvert::try_convert(v)?;
                current.set_border_left(parse_border(ruby, &b)?)
            }
            "border_right" => {
                let b: String = magnus::TryConvert::try_convert(v)?;
                current.set_border_right(parse_border(ruby, &b)?)
            }
            "border_color" => {
                let c: String = magnus::TryConvert::try_convert(v)?;
                current.set_border_color(parse_color(ruby, &c)?)
            }
            "text_wrap" => {
                if magnus::TryConvert::try_convert(v)? {
                    current.set_text_wrap()
                } else {
                    current
                }
            }
            "shrink" => {
                if magnus::TryConvert::try_convert(v)? {
                    current.set_shrink()
                } else {
                    current
                }
            }
            "indent" => {
                let ind: u8 = magnus::TryConvert::try_convert(v)?;
                current.set_indent(ind)
            }
            "rotation" => {
                let rot: i16 = magnus::TryConvert::try_convert(v)?;
                current.set_rotation(rot)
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
            // Fast path: UTF-8 string borrowed zero-copy; fallback: transcode Shift_JIS / EUC-JP etc. to UTF-8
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

        // Native Ruby Time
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

        // Formula wrapper (Oxcel::Formula)
        if val.respond_to("_oxcel_formula", false)? {
            let formula: String = val.funcall("_oxcel_formula", ())?;
            match fmt {
                Some(f) => self.ws.write_formula_with_format(row, col, formula.as_str(), f),
                None => self.ws.write_formula(row, col, formula.as_str()),
            }
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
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
                Some(f) => self.ws.write_url_with_format(row, col, link, f),
                None => self.ws.write_url(row, col, link),
            }
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
            return Ok(());
        }

        // Ruby Date / DateTime / ActiveSupport::TimeWithZone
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

        // Fallback: BigDecimal / Numeric -> float, anything else -> to_s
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

    fn borrow_state_mut(&self, ruby: &Ruby) -> Result<std::cell::RefMut<'_, WriterState>, Error> {
        self.state
            .try_borrow_mut()
            .map_err(|_| oxcel_err(ruby, "workbook is currently busy (re-entrant call)"))
    }

    fn add_format(ruby: &Ruby, rb_self: &Self, opts: RHash) -> Result<usize, Error> {
        let fmt = build_format(ruby, opts)?;
        let mut st = rb_self.borrow_state_mut(ruby)?;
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

    fn write_row(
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

    fn write_rows(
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

    fn write_cell(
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

    fn autofilter(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        first_row: u32,
        first_col: u16,
        last_row: u32,
        last_col: u16,
    ) -> Result<(), Error> {
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let wb = st
            .workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        ws.autofilter(first_row, first_col, last_row, last_col)
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
        Ok(())
    }

    fn set_column_width(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        col: u16,
        width: f64,
    ) -> Result<(), Error> {
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let wb = st
            .workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        ws.set_column_width(col, width)
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
        Ok(())
    }

    fn set_row_height(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        row: u32,
        height: f64,
    ) -> Result<(), Error> {
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let wb = st
            .workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        ws.set_row_height(row, height)
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
        Ok(())
    }

    fn set_freeze_panes(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        row: u32,
        col: u16,
    ) -> Result<(), Error> {
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let wb = st
            .workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        ws.set_freeze_panes(row, col)
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
        Ok(())
    }

    fn autofit(ruby: &Ruby, rb_self: &Self, sheet_idx: usize) -> Result<(), Error> {
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let wb = st
            .workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        ws.autofit();
        Ok(())
    }

    fn set_tab_color(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        hex: String,
    ) -> Result<(), Error> {
        let color = parse_color(ruby, &hex)?;
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let wb = st
            .workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        ws.set_tab_color(color);
        Ok(())
    }

    fn set_screen_gridlines(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        enable: bool,
    ) -> Result<(), Error> {
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let wb = st
            .workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        ws.set_screen_gridlines(enable);
        Ok(())
    }

    fn protect(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        password: Option<String>,
    ) -> Result<(), Error> {
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let wb = st
            .workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        match password {
            Some(ref pw) => {
                ws.protect_with_password(pw);
            }
            None => {
                ws.protect();
            }
        }
        Ok(())
    }

    fn insert_note(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        row: u32,
        col: u16,
        text: String,
    ) -> Result<(), Error> {
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let wb = st
            .workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        let note = Note::new(&text);
        ws.insert_note(row, col, &note)
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn add_dropdown(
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
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let wb = st
            .workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;
        ws.add_data_validation(first_row, first_col, last_row, last_col, &dv)
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
        Ok(())
    }

    fn set_page_setup(
        ruby: &Ruby,
        rb_self: &Self,
        sheet_idx: usize,
        opts: RHash,
    ) -> Result<(), Error> {
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let wb = st
            .workbook
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "workbook already closed"))?;
        let ws = wb
            .worksheet_from_index(sheet_idx)
            .map_err(|e| Error::new(ruby.exception_arg_error(), e.to_string()))?;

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
        })?;
        Ok(())
    }

    fn save(ruby: &Ruby, rb_self: &Self, path: String) -> Result<(), Error> {
        let mut st = rb_self.borrow_state_mut(ruby)?;
        let mut wb = st
            .workbook
            .take()
            .ok_or_else(|| closed_err(ruby, "workbook already saved"))?;
        wb.save(&path)
            .map_err(|e| file_err(ruby, e.to_string()))?;
        Ok(())
    }

    fn to_bytes(ruby: &Ruby, rb_self: &Self) -> Result<RString, Error> {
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

#[magnus::init]
fn init(ruby: &Ruby) -> Result<(), Error> {
    let module = ruby.define_module("Oxcel")?;

    let err_cls = module.define_error("Error", ruby.exception_standard_error())?;
    module.define_error("FileError", err_cls)?;
    module.define_error("ClosedWorkbookError", err_cls)?;

    let reader_cls = module.define_class("NativeReader", ruby.class_object())?;
    reader_cls.define_singleton_method("open", function!(NativeReader::open, 2))?;
    reader_cls.define_singleton_method("open_bytes", function!(NativeReader::open_bytes, 2))?;
    reader_cls.define_method("sheet_names", method!(NativeReader::sheet_names, 0))?;
    reader_cls.define_method("sheets_metadata", method!(NativeReader::sheets_metadata, 0))?;
    reader_cls.define_method("dimensions", method!(NativeReader::dimensions, 1))?;
    reader_cls.define_method("merged_regions", method!(NativeReader::merged_regions, 1))?;
    reader_cls.define_method("formulas", method!(NativeReader::formulas, 1))?;
    reader_cls.define_method("read_sheet", method!(NativeReader::read_sheet, 2))?;
    reader_cls.define_method("each_row", method!(NativeReader::each_row, 3))?;

    let writer_cls = module.define_class("NativeWriter", ruby.class_object())?;
    writer_cls.define_singleton_method("new", function!(NativeWriter::new, 0))?;
    writer_cls.define_method("add_format", method!(NativeWriter::add_format, 1))?;
    writer_cls.define_method("add_sheet", method!(NativeWriter::add_sheet, 2))?;
    writer_cls.define_method("write_row", method!(NativeWriter::write_row, 5))?;
    writer_cls.define_method("write_rows", method!(NativeWriter::write_rows, 5))?;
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
    writer_cls.define_method("set_tab_color", method!(NativeWriter::set_tab_color, 2))?;
    writer_cls.define_method(
        "set_screen_gridlines",
        method!(NativeWriter::set_screen_gridlines, 2),
    )?;
    writer_cls.define_method("protect", method!(NativeWriter::protect, 2))?;
    writer_cls.define_method("insert_note", method!(NativeWriter::insert_note, 4))?;
    writer_cls.define_method("add_dropdown", method!(NativeWriter::add_dropdown, 9))?;
    writer_cls.define_method("set_page_setup", method!(NativeWriter::set_page_setup, 2))?;
    writer_cls.define_method("save", method!(NativeWriter::save, 1))?;
    writer_cls.define_method("to_bytes", method!(NativeWriter::to_bytes, 0))?;

    Ok(())
}
