use std::cell::{Cell, RefCell};
use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek};

use calamine::{
    open_workbook_auto, open_workbook_auto_from_rs, open_workbook_from_rs, Data, DataRef,
    ExcelDateTime, Ods, Range, Reader, SheetType, SheetVisible, Sheets, Xls, Xlsb, Xlsx,
};
use chrono::{Datelike, Timelike};
use magnus::{prelude::*, Error, RArray, RHash, RString, Ruby, Value};

use crate::error::{closed_err, file_err, oxcel_err};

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
pub struct NativeReader {
    cached_sheet_names: Vec<String>,
    closed: Cell<bool>,
    source: RefCell<Option<WorkbookSource>>,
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
            closed: Cell::new(false),
            source: RefCell::new(Some(source)),
        }
    }

    fn with_source<T, F>(&self, ruby: &Ruby, busy_msg: &str, f: F) -> Result<T, Error>
    where
        F: FnOnce(&WorkbookSource) -> Result<T, Error>,
    {
        if self.closed.get() {
            return Err(closed_err(ruby, "reader already closed"));
        }
        let guard = self
            .source
            .try_borrow()
            .map_err(|_| oxcel_err(ruby, busy_msg))?;
        let src = guard
            .as_ref()
            .ok_or_else(|| closed_err(ruby, "reader already closed"))?;
        f(src)
    }

    fn with_source_mut<T, F>(&self, ruby: &Ruby, f: F) -> Result<T, Error>
    where
        F: FnOnce(&mut WorkbookSource) -> Result<T, Error>,
    {
        if self.closed.get() {
            return Err(closed_err(ruby, "reader already closed"));
        }
        let mut guard = self.source.try_borrow_mut().map_err(|_| {
            oxcel_err(
                ruby,
                "reader is currently streaming; open a separate Oxcel::Reader for nested reads",
            )
        })?;
        let src = guard
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "reader already closed"))?;
        f(src)
    }

    pub fn open(ruby: &Ruby, path: String, format: Option<String>) -> Result<Self, Error> {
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

    pub fn open_bytes(ruby: &Ruby, bytes: RString, format: Option<String>) -> Result<Self, Error> {
        let data = unsafe { bytes.as_slice().to_vec() };
        let sheets = match format {
            Some(fmt) => open_typed_rs(ruby, Cursor::new(data), &fmt)?,
            None => open_workbook_auto_from_rs(Cursor::new(data))
                .map_err(|e| file_err(ruby, format!("Failed to open workbook from bytes: {e}")))?,
        };
        Ok(Self::from_source(WorkbookSource::Memory(sheets)))
    }

    pub fn close(&self) {
        self.closed.set(true);
        if let Ok(mut guard) = self.source.try_borrow_mut() {
            guard.take();
        }
    }

    pub fn is_closed(&self) -> bool {
        self.closed.get()
            || self
                .source
                .try_borrow()
                .map(|guard| guard.is_none())
                .unwrap_or(false)
    }

    pub fn sheet_names(&self) -> Vec<String> {
        self.cached_sheet_names.clone()
    }

    pub fn sheets_metadata(ruby: &Ruby, rb_self: &Self) -> Result<RArray, Error> {
        rb_self.with_source(
            ruby,
            "reader is currently streaming; cannot call sheets_metadata re-entrantly",
            |src| {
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
            },
        )
    }

    pub fn dimensions(ruby: &Ruby, rb_self: &Self, name: String) -> Result<(usize, usize), Error> {
        rb_self.with_source_mut(ruby, |src| {
            let range = src
                .worksheet_range(&name)
                .map_err(|e| oxcel_err(ruby, format!("Failed to read sheet {name:?}: {e}")))?;
            Ok((range.height(), range.width()))
        })
    }

    pub fn merged_regions(ruby: &Ruby, rb_self: &Self, name: String) -> Result<RArray, Error> {
        rb_self.with_source_mut(ruby, |src| {
            let dims = match src {
                WorkbookSource::File(Sheets::Xlsx(x)) => x
                    .merge_cells_by_sheet_name(&name)
                    .map_err(|e| {
                        oxcel_err(ruby, format!("Failed to read merged cells in {name:?}: {e}"))
                    })?,
                WorkbookSource::Memory(Sheets::Xlsx(x)) => x
                    .merge_cells_by_sheet_name(&name)
                    .map_err(|e| {
                        oxcel_err(ruby, format!("Failed to read merged cells in {name:?}: {e}"))
                    })?,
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
        })
    }

    pub fn formulas(ruby: &Ruby, rb_self: &Self, name: String) -> Result<RHash, Error> {
        rb_self.with_source_mut(ruby, |src| {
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
        })
    }

    pub fn read_sheet(
        ruby: &Ruby,
        rb_self: &Self,
        name: String,
        coerce_integers: bool,
    ) -> Result<RArray, Error> {
        rb_self.with_source_mut(ruby, |src| {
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
        })
    }

    pub fn each_row(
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

        rb_self.with_source_mut(ruby, |src| {
            match src {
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
        })
    }
}
