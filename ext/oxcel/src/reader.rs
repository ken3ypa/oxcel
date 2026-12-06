use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek};

use calamine::{
    open_workbook_auto, open_workbook_auto_from_rs, open_workbook_from_rs, Data, DataRef,
    Dimensions, ExcelDateTime, Ods, Range, Reader, SheetType, SheetVisible, Sheets, Xls, Xlsb,
    Xlsx,
};
use chrono::{Datelike, Timelike};
use magnus::{prelude::*, Error, RArray, RHash, RString, Ruby, Value};

use crate::crypto::{maybe_decrypt, DecryptOutcome};
use crate::error::{cell_error_value, closed_err, file_err, oxcel_err};
use crate::gvl::without_gvl;

const STREAM_INITIAL_CAPA_LIMIT: usize = 256;
const EXCEL_MAX_COL_COUNT: usize = 16_384;
const MAX_EXPANDED_MERGE_CELLS: u64 = 10_000_000;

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

    fn merged_regions_raw(&mut self, name: &str) -> Result<Vec<Dimensions>, calamine::Error> {
        match self {
            WorkbookSource::File(Sheets::Xlsx(x)) => x
                .merge_cells_by_sheet_name(name)
                .map_err(calamine::Error::Xlsx),
            WorkbookSource::Memory(Sheets::Xlsx(x)) => x
                .merge_cells_by_sheet_name(name)
                .map_err(calamine::Error::Xlsx),
            WorkbookSource::File(Sheets::Xlsb(x)) => x
                .merge_cells_by_sheet_name(name)
                .map_err(calamine::Error::Xlsb),
            WorkbookSource::Memory(Sheets::Xlsb(x)) => x
                .merge_cells_by_sheet_name(name)
                .map_err(calamine::Error::Xlsb),
            WorkbookSource::File(Sheets::Xls(x)) => x
                .merge_cells_by_sheet_name(name)
                .map_err(calamine::Error::Xls),
            WorkbookSource::Memory(Sheets::Xls(x)) => x
                .merge_cells_by_sheet_name(name)
                .map_err(calamine::Error::Xls),
            _ => Ok(Vec::new()),
        }
    }

    /// Computes `(rows, cols)` in O(1) time/memory for XLSX and XLSB sheets that declare
    /// non-trivial `<dimension>` / `BrtWsDim` headers, falling back safely to full range
    /// inspection only when headers are missing, ambiguous `(0,0)..(0,0)`, or on XLS/ODS.
    fn dimensions(&mut self, name: &str) -> Result<(usize, usize), calamine::Error> {
        match self {
            WorkbookSource::File(Sheets::Xlsx(x)) => xlsx_dimensions(x, name),
            WorkbookSource::Memory(Sheets::Xlsx(x)) => xlsx_dimensions(x, name),
            WorkbookSource::File(Sheets::Xlsb(x)) => xlsb_dimensions(x, name),
            WorkbookSource::Memory(Sheets::Xlsb(x)) => xlsb_dimensions(x, name),
            _ => {
                let range = self.worksheet_range(name)?;
                Ok((range.height(), range.width()))
            }
        }
    }
}

fn dims_valid(dims: Dimensions) -> bool {
    dims.end.0 >= dims.start.0
        && dims.end.1 >= dims.start.1
        && (dims.start != (0, 0) || dims.end != (0, 0))
}

fn xlsx_dimensions<RS: Read + Seek>(
    xlsx: &mut Xlsx<RS>,
    name: &str,
) -> Result<(usize, usize), calamine::Error> {
    {
        let mut cells = xlsx
            .worksheet_cells_reader(name)
            .map_err(calamine::Error::Xlsx)?;
        let dims = cells.dimensions();
        if dims_valid(dims) {
            return Ok((
                (dims.end.0 - dims.start.0).saturating_add(1) as usize,
                (dims.end.1 - dims.start.1).saturating_add(1) as usize,
            ));
        }
        if cells.next_cell().map_err(calamine::Error::Xlsx)?.is_none() {
            return Ok((0, 0));
        }
    }
    let range = xlsx.worksheet_range(name).map_err(calamine::Error::Xlsx)?;
    Ok((range.height(), range.width()))
}

fn xlsb_dimensions<RS: Read + Seek>(
    xlsb: &mut Xlsb<RS>,
    name: &str,
) -> Result<(usize, usize), calamine::Error> {
    {
        let mut cells = xlsb
            .worksheet_cells_reader(name)
            .map_err(calamine::Error::Xlsb)?;
        let dims = cells.dimensions();
        if dims_valid(dims) {
            return Ok((
                (dims.end.0 - dims.start.0).saturating_add(1) as usize,
                (dims.end.1 - dims.start.1).saturating_add(1) as usize,
            ));
        }
        if cells.next_cell().map_err(calamine::Error::Xlsb)?.is_none() {
            return Ok((0, 0));
        }
    }
    let range = xlsb.worksheet_range(name).map_err(calamine::Error::Xlsb)?;
    Ok((range.height(), range.width()))
}

struct BusyGuard<'a>(&'a Cell<bool>);

impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

#[magnus::wrap(class = "Oxcel::NativeReader", free_immediately, size)]
pub struct NativeReader {
    cached_sheet_names: Vec<String>,
    closed: Cell<bool>,
    busy: Cell<bool>,
    source: RefCell<Option<WorkbookSource>>,
}

fn excel_datetime_to_ruby(ruby: &Ruby, dt: &ExcelDateTime) -> Result<Value, Error> {
    if let Some(ndt) = dt.as_datetime() {
        let serial = dt.as_f64();
        let is_pure_date = (serial - serial.round()).abs() < 1e-9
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
        let usec = ndt.nanosecond() / 1_000;
        if usec > 0 {
            time_cls.funcall(
                "utc",
                (
                    ndt.year(),
                    ndt.month(),
                    ndt.day(),
                    ndt.hour(),
                    ndt.minute(),
                    ndt.second(),
                    usec,
                ),
            )
        } else {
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
        }
    } else {
        Ok(ruby.float_from_f64(dt.as_f64()).as_value())
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "guarded by is_finite, fract == 0.0, and strict i64 range bounds"
)]
fn float_to_ruby(ruby: &Ruby, f: f64, coerce_integers: bool) -> Value {
    if coerce_integers
        && f.is_finite()
        && f.fract() == 0.0
        && f >= (i64::MIN as f64)
        && f < (i64::MAX as f64)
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
        Data::Error(e) => cell_error_value(ruby, &e.to_string()),
    }
}

fn data_ref_to_ruby(
    ruby: &Ruby,
    cell: &DataRef<'_>,
    coerce_integers: bool,
) -> Result<Value, Error> {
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
        DataRef::Error(e) => cell_error_value(ruby, &e.to_string()),
    }
}

/// Tracks merged-cell anchor values using owned Rust `Data` (never Ruby `Value`s) so
/// merged-range expansion stays 100% GC-safe under streaming and `GC.stress = true`.
/// Uses a row-ordered sweep line (`O(1)` anchor lookup, `O(active)` per row) and prunes
/// completed merge anchors as streaming advances.
struct MergeTracker {
    regions: Vec<Dimensions>,
    anchor_coords: HashSet<(u32, u32)>,
    anchors: HashMap<(u32, u32), Data>,
    active: Vec<Dimensions>,
    next_region_idx: usize,
    max_end_row: u32,
}

impl MergeTracker {
    fn new(mut regions: Vec<Dimensions>) -> Result<Self, String> {
        regions.retain(|d| d.end.0 >= d.start.0 && d.end.1 >= d.start.1);
        for d in &regions {
            let rows = u64::from(d.end.0 - d.start.0).saturating_add(1);
            let cols = u64::from(d.end.1 - d.start.1).saturating_add(1);
            if rows.saturating_mul(cols) > MAX_EXPANDED_MERGE_CELLS {
                return Err(format!(
                    "merged region ({},{})..({},{}) exceeds safety expansion limit ({MAX_EXPANDED_MERGE_CELLS} cells)",
                    d.start.0, d.start.1, d.end.0, d.end.1
                ));
            }
        }
        regions.sort_unstable_by_key(|d| (d.start.0, d.start.1));
        let anchor_coords: HashSet<(u32, u32)> = regions.iter().map(|d| d.start).collect();
        let max_end_row = regions.iter().map(|d| d.end.0).max().unwrap_or(0);
        Ok(Self {
            regions,
            anchor_coords,
            anchors: HashMap::new(),
            active: Vec::new(),
            next_region_idx: 0,
            max_end_row,
        })
    }

    fn record_if_anchor(&mut self, r: u32, c: u32, val: &DataRef<'_>) {
        if self.anchor_coords.contains(&(r, c)) && !matches!(val, DataRef::Empty) {
            self.anchors.insert((r, c), Data::from(val.clone()));
        }
    }

    fn advance_to_row(&mut self, row_idx: u32) {
        let mut i = 0;
        while i < self.active.len() {
            if self.active[i].end.0 < row_idx {
                let expired = self.active.swap_remove(i);
                self.anchors.remove(&expired.start);
            } else {
                i += 1;
            }
        }
        while self.next_region_idx < self.regions.len()
            && self.regions[self.next_region_idx].start.0 <= row_idx
        {
            let region = self.regions[self.next_region_idx];
            self.next_region_idx += 1;
            if region.end.0 >= row_idx {
                self.active.push(region);
            } else {
                self.anchors.remove(&region.start);
            }
        }
    }

    fn apply_to_row(
        &mut self,
        ruby: &Ruby,
        row_pos: (u32, u32),
        rb_row: &RArray,
        has_non_nil: &mut bool,
        observed_max_cols: &mut usize,
        coerce_integers: bool,
    ) -> Result<(), Error> {
        let (row_idx, start_col) = row_pos;
        self.advance_to_row(row_idx);
        for d in &self.active {
            let Some(anchor) = self.anchors.get(&d.start) else {
                continue;
            };
            if matches!(anchor, Data::Empty) {
                continue;
            }
            for col in d.start.1..=d.end.1 {
                if col < start_col {
                    continue;
                }
                let rel_col = (col - start_col) as usize;
                let existing: Value = rb_row.entry(rel_col as isize)?;
                if existing.is_nil() {
                    let rb_val = data_to_ruby(ruby, anchor, coerce_integers)?;
                    rb_row.store(rel_col as isize, rb_val)?;
                    *has_non_nil = true;
                    if rel_col + 1 > *observed_max_cols {
                        *observed_max_cols = rel_col + 1;
                    }
                }
            }
        }
        Ok(())
    }

    fn has_active_merge_at_row(&mut self, row_idx: u32) -> bool {
        self.advance_to_row(row_idx);
        self.active
            .iter()
            .any(|d| self.anchors.contains_key(&d.start))
    }
}

#[derive(Clone, Copy)]
struct StreamOptions {
    coerce_integers: bool,
    skip_empty: bool,
    expand_merged: bool,
    preserve_leading_empty: bool,
}

/// Core streaming cell-to-row loop shared by XLSX and XLSB cell readers.
/// All Ruby Values are stored directly into GC-managed `RArray` instances (never in an unmarked
/// Rust heap `Vec<Value>`), ensuring safety under Ruby GC compaction and `GC.stress = true`.
fn stream_cells<'a, I, E>(
    ruby: &Ruby,
    name: &str,
    dims: Dimensions,
    mut next_cell: I,
    opts: StreamOptions,
    mut merge_tracker: Option<MergeTracker>,
) -> Result<(), Error>
where
    I: FnMut() -> Result<Option<calamine::Cell<DataRef<'a>>>, E>,
    E: std::fmt::Display,
{
    let has_valid_dims = dims_valid(dims);
    let mut start_col = if opts.preserve_leading_empty {
        0
    } else if has_valid_dims {
        dims.start.1
    } else {
        0
    };
    let initial_capa = if has_valid_dims {
        ((dims.end.1.saturating_sub(start_col) + 1) as usize).min(STREAM_INITIAL_CAPA_LIMIT)
    } else {
        16
    };
    let mut observed_max_cols: usize = 0;

    let mut current_row_idx: Option<u32> = None;
    let mut current_row: Option<RArray> = None;
    let mut current_row_has_non_nil = false;

    while let Some(cell) = next_cell()
        .map_err(|e| oxcel_err(ruby, format!("Failed reading cell in sheet {name:?}: {e}")))?
    {
        let (r, c) = cell.get_position();
        if c < start_col {
            start_col = 0;
        }
        if let Some(ref mut tracker) = merge_tracker {
            tracker.record_if_anchor(r, c, cell.get_value());
        }
        let val = data_ref_to_ruby(ruby, cell.get_value(), opts.coerce_integers)?;

        match current_row_idx {
            None => {
                if opts.preserve_leading_empty && !opts.skip_empty && r > 0 {
                    for _ in 0..r {
                        let _: Value = ruby.yield_value(ruby.ary_new())?;
                    }
                }
                current_row_idx = Some(r);
                current_row = Some(ruby.ary_new_capa(initial_capa));
                current_row_has_non_nil = false;
            }
            Some(prev_r) if r != prev_r => {
                if let Some(rb_row) = current_row.take() {
                    if let Some(ref mut tracker) = merge_tracker {
                        tracker.apply_to_row(
                            ruby,
                            (prev_r, start_col),
                            &rb_row,
                            &mut current_row_has_non_nil,
                            &mut observed_max_cols,
                            opts.coerce_integers,
                        )?;
                    }
                    if !opts.skip_empty || current_row_has_non_nil {
                        let _: Value = ruby.yield_value(rb_row)?;
                    }
                }

                if r > prev_r + 1 {
                    let blank_width = observed_max_cols.min(EXCEL_MAX_COL_COUNT);
                    for gap_r in (prev_r + 1)..r {
                        let has_merge = merge_tracker
                            .as_mut()
                            .is_some_and(|t| t.has_active_merge_at_row(gap_r));
                        if opts.skip_empty && !has_merge {
                            continue;
                        }
                        let blank = ruby.ary_new_capa(blank_width);
                        for _ in 0..blank_width {
                            blank.push(ruby.qnil())?;
                        }
                        let mut gap_non_nil = false;
                        if let Some(ref mut tracker) = merge_tracker {
                            tracker.apply_to_row(
                                ruby,
                                (gap_r, start_col),
                                &blank,
                                &mut gap_non_nil,
                                &mut observed_max_cols,
                                opts.coerce_integers,
                            )?;
                        }
                        if !opts.skip_empty || gap_non_nil {
                            let _: Value = ruby.yield_value(blank)?;
                        }
                    }
                }

                current_row_idx = Some(r);
                current_row = Some(ruby.ary_new_capa(initial_capa));
                current_row_has_non_nil = false;
            }
            _ => {}
        }

        let rel_col = c.saturating_sub(start_col) as usize;
        if rel_col + 1 > observed_max_cols {
            observed_max_cols = rel_col + 1;
        }
        if !val.is_nil() {
            current_row_has_non_nil = true;
        }
        if let Some(ref rb_row) = current_row {
            rb_row.store(rel_col as isize, val)?;
        }
    }

    if let (Some(last_r), Some(rb_row)) = (current_row_idx, current_row.take()) {
        if let Some(ref mut tracker) = merge_tracker {
            tracker.apply_to_row(
                ruby,
                (last_r, start_col),
                &rb_row,
                &mut current_row_has_non_nil,
                &mut observed_max_cols,
                opts.coerce_integers,
            )?;
        }
        if !opts.skip_empty || current_row_has_non_nil {
            let _: Value = ruby.yield_value(rb_row)?;
        }

        if let Some(ref mut tracker) = merge_tracker {
            if tracker.max_end_row > last_r {
                let blank_width = observed_max_cols.min(EXCEL_MAX_COL_COUNT);
                for tail_r in (last_r + 1)..=tracker.max_end_row {
                    if !tracker.has_active_merge_at_row(tail_r) {
                        continue;
                    }
                    let tail_row = ruby.ary_new_capa(blank_width);
                    for _ in 0..blank_width {
                        tail_row.push(ruby.qnil())?;
                    }
                    let mut tail_non_nil = false;
                    tracker.apply_to_row(
                        ruby,
                        (tail_r, start_col),
                        &tail_row,
                        &mut tail_non_nil,
                        &mut observed_max_cols,
                        opts.coerce_integers,
                    )?;
                    if !opts.skip_empty || tail_non_nil {
                        let _: Value = ruby.yield_value(tail_row)?;
                    }
                }
            }
        }
    }

    Ok(())
}

fn stream_xlsx_rows<RS: Read + Seek>(
    ruby: &Ruby,
    xlsx: &mut Xlsx<RS>,
    name: &str,
    opts: StreamOptions,
) -> Result<(), Error> {
    let merge_tracker = if opts.expand_merged {
        let regions = xlsx.merge_cells_by_sheet_name(name).map_err(|e| {
            oxcel_err(
                ruby,
                format!("Failed reading merged cells in {name:?}: {e}"),
            )
        })?;
        if regions.is_empty() {
            None
        } else {
            Some(MergeTracker::new(regions).map_err(|msg| oxcel_err(ruby, msg))?)
        }
    } else {
        None
    };

    let mut dims = {
        let reader = xlsx
            .worksheet_cells_reader(name)
            .map_err(|e| oxcel_err(ruby, format!("Failed to stream sheet {name:?}: {e}")))?;
        reader.dimensions()
    };
    if !opts.preserve_leading_empty && dims_valid(dims) && dims.start.1 > 0 {
        let mut scan = xlsx
            .worksheet_cells_reader(name)
            .map_err(|e| oxcel_err(ruby, format!("Failed to stream sheet {name:?}: {e}")))?;
        let mut min_col = dims.start.1;
        while let Some(cell) = scan
            .next_cell()
            .map_err(|e| oxcel_err(ruby, format!("Failed reading cell in sheet {name:?}: {e}")))?
        {
            let (_, c) = cell.get_position();
            if c < min_col {
                min_col = c;
                if min_col == 0 {
                    break;
                }
            }
        }
        dims.start.1 = min_col;
    }

    let mut reader = xlsx
        .worksheet_cells_reader(name)
        .map_err(|e| oxcel_err(ruby, format!("Failed to stream sheet {name:?}: {e}")))?;

    stream_cells(ruby, name, dims, || reader.next_cell(), opts, merge_tracker)
}

fn stream_xlsb_rows<RS: Read + Seek>(
    ruby: &Ruby,
    xlsb: &mut Xlsb<RS>,
    name: &str,
    opts: StreamOptions,
) -> Result<(), Error> {
    let merge_tracker = if opts.expand_merged {
        let regions = xlsb.merge_cells_by_sheet_name(name).map_err(|e| {
            oxcel_err(
                ruby,
                format!("Failed reading merged cells in {name:?}: {e}"),
            )
        })?;
        if regions.is_empty() {
            None
        } else {
            Some(MergeTracker::new(regions).map_err(|msg| oxcel_err(ruby, msg))?)
        }
    } else {
        None
    };

    let mut dims = {
        let reader = xlsb
            .worksheet_cells_reader(name)
            .map_err(|e| oxcel_err(ruby, format!("Failed to stream sheet {name:?}: {e}")))?;
        reader.dimensions()
    };
    if !opts.preserve_leading_empty && dims_valid(dims) && dims.start.1 > 0 {
        let mut scan = xlsb
            .worksheet_cells_reader(name)
            .map_err(|e| oxcel_err(ruby, format!("Failed to stream sheet {name:?}: {e}")))?;
        let mut min_col = dims.start.1;
        while let Some(cell) = scan
            .next_cell()
            .map_err(|e| oxcel_err(ruby, format!("Failed reading cell in sheet {name:?}: {e}")))?
        {
            let (_, c) = cell.get_position();
            if c < min_col {
                min_col = c;
                if min_col == 0 {
                    break;
                }
            }
        }
        dims.start.1 = min_col;
    }

    let mut reader = xlsb
        .worksheet_cells_reader(name)
        .map_err(|e| oxcel_err(ruby, format!("Failed to stream sheet {name:?}: {e}")))?;

    stream_cells(ruby, name, dims, || reader.next_cell(), opts, merge_tracker)
}

enum OpenError {
    UnsupportedFormat(String),
    IoOrFormat(String),
}

fn open_typed_rs_pure<RS: Read + Seek>(data: RS, fmt: &str) -> Result<Sheets<RS>, OpenError> {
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
            return Err(OpenError::UnsupportedFormat(format!(
                "unsupported format: {other:?} (expected :xlsx, :xlsm, :xlsb, :xls, :ods)"
            )));
        }
    };
    result.map_err(|e| OpenError::IoOrFormat(format!("Failed to open workbook: {e}")))
}

fn is_ole2_encrypted_file(path: &str) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 8];
    if file.read_exact(&mut magic).is_err() {
        return false;
    }
    if magic != [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1] {
        return false;
    }
    let Ok(file2) = File::open(path) else {
        return false;
    };
    let Ok(comp) = cfb::CompoundFile::open(BufReader::new(file2)) else {
        return false;
    };
    comp.exists("EncryptionInfo") && comp.exists("EncryptedPackage")
}

fn open_path_pure(
    path: &str,
    format: Option<&str>,
    password: Option<&str>,
) -> Result<WorkbookSource, OpenError> {
    if is_ole2_encrypted_file(path) {
        let raw = std::fs::read(path)
            .map_err(|e| OpenError::IoOrFormat(format!("Failed to open file {path:?}: {e}")))?;
        return open_bytes_pure(raw, format, password);
    }

    if let Some(fmt) = format {
        let file = File::open(path)
            .map_err(|e| OpenError::IoOrFormat(format!("Failed to open file {path:?}: {e}")))?;
        let sheets = open_typed_rs_pure(BufReader::new(file), fmt)?;
        return Ok(WorkbookSource::File(sheets));
    }

    match open_workbook_auto(path) {
        Ok(sheets) => Ok(WorkbookSource::File(sheets)),
        Err(first_err) => {
            if let Ok(mut file) = File::open(path) {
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
                        if let Ok(f2) = File::open(path) {
                            if let Ok(sheets) = open_typed_rs_pure(BufReader::new(f2), fmt) {
                                return Ok(WorkbookSource::File(sheets));
                            }
                        }
                    }
                    let mut bytes = Vec::new();
                    if let Ok(mut f3) = File::open(path) {
                        if f3.read_to_end(&mut bytes).is_ok() {
                            if let Ok(sheets) = open_workbook_auto_from_rs(Cursor::new(bytes)) {
                                return Ok(WorkbookSource::Memory(sheets));
                            }
                        }
                    }
                }
            }
            Err(OpenError::IoOrFormat(format!(
                "Failed to open workbook {path:?}: {first_err}"
            )))
        }
    }
}

fn open_bytes_pure(
    data: Vec<u8>,
    format: Option<&str>,
    password: Option<&str>,
) -> Result<WorkbookSource, OpenError> {
    let resolved_data = match maybe_decrypt(&data, password) {
        Ok(DecryptOutcome::NotEncrypted) => data,
        Ok(DecryptOutcome::Decrypted(plain)) => plain,
        Err(msg) => return Err(OpenError::IoOrFormat(msg)),
    };
    let sheets = match format {
        Some(fmt) => open_typed_rs_pure(Cursor::new(resolved_data), fmt)?,
        None => open_workbook_auto_from_rs(Cursor::new(resolved_data)).map_err(|e| {
            OpenError::IoOrFormat(format!("Failed to open workbook from bytes: {e}"))
        })?,
    };
    Ok(WorkbookSource::Memory(sheets))
}

fn map_open_err(ruby: &Ruby, err: OpenError) -> Error {
    match err {
        OpenError::UnsupportedFormat(msg) => Error::new(ruby.exception_arg_error(), msg),
        OpenError::IoOrFormat(msg) => file_err(ruby, msg),
    }
}

fn expand_range_merged(range: &mut Range<Data>, merged: &[Dimensions]) -> Result<(), String> {
    if merged.is_empty() {
        return Ok(());
    }
    let Some((start_r, start_c)) = range.start() else {
        return Ok(());
    };
    let Some((mut end_r, mut end_c)) = range.end() else {
        return Ok(());
    };

    let mut target_end_r = end_r;
    let mut target_end_c = end_c;
    for d in merged {
        let Some(anchor_val) = range.get_value(d.start) else {
            continue;
        };
        if matches!(anchor_val, Data::Empty) {
            continue;
        }
        if d.end.0 >= d.start.0 && d.end.1 >= d.start.1 {
            let merge_rows = u64::from(d.end.0 - d.start.0).saturating_add(1);
            let merge_cols = u64::from(d.end.1 - d.start.1).saturating_add(1);
            if merge_rows.saturating_mul(merge_cols) > MAX_EXPANDED_MERGE_CELLS {
                return Err(format!(
                    "merged region ({},{})..({},{}) exceeds safety expansion limit ({MAX_EXPANDED_MERGE_CELLS} cells)",
                    d.start.0, d.start.1, d.end.0, d.end.1
                ));
            }
            let capped_r = d.end.0.min(start_r.saturating_add(1_048_575));
            let capped_c = d.end.1.min(start_c.saturating_add(16_383));
            target_end_r = target_end_r.max(capped_r);
            target_end_c = target_end_c.max(capped_c);
        }
    }

    if target_end_r > end_r || target_end_c > end_c {
        let total_rows = u64::from(target_end_r - start_r).saturating_add(1);
        let total_cols = u64::from(target_end_c - start_c).saturating_add(1);
        if total_rows.saturating_mul(total_cols) > MAX_EXPANDED_MERGE_CELLS {
            return Err(format!(
                "merged range expansion ({total_rows}x{total_cols} cells) exceeds safety limit ({MAX_EXPANDED_MERGE_CELLS} cells)"
            ));
        }
        let mut resized = Range::new((start_r, start_c), (target_end_r, target_end_c));
        for (rel_r, rel_c, val) in range.used_cells() {
            if let (Ok(dr), Ok(dc)) = (u32::try_from(rel_r), u32::try_from(rel_c)) {
                resized.set_value((start_r + dr, start_c + dc), val.clone());
            }
        }
        *range = resized;
        end_r = target_end_r;
        end_c = target_end_c;
    }

    for d in merged {
        let Some(anchor_val) = range.get_value(d.start).cloned() else {
            continue;
        };
        if matches!(anchor_val, Data::Empty) {
            continue;
        }
        let r_from = d.start.0.max(start_r);
        let r_to = d.end.0.min(end_r);
        let c_from = d.start.1.max(start_c);
        let c_to = d.end.1.min(end_c);
        for r in r_from..=r_to {
            for c in c_from..=c_to {
                if (r, c) == d.start {
                    continue;
                }
                if range
                    .get_value((r, c))
                    .is_none_or(|v| matches!(v, Data::Empty))
                {
                    range.set_value((r, c), anchor_val.clone());
                }
            }
        }
    }
    Ok(())
}

impl NativeReader {
    fn from_source(source: WorkbookSource) -> Self {
        let cached_sheet_names = source.sheet_names();
        Self {
            cached_sheet_names,
            closed: Cell::new(false),
            busy: Cell::new(false),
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
        if self.busy.get() {
            return Err(oxcel_err(ruby, busy_msg));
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
        if self.busy.get() {
            return Err(oxcel_err(
                ruby,
                "reader is currently streaming; open a separate Oxcel::Reader for nested reads",
            ));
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

    /// Takes ownership of the underlying `WorkbookSource` temporarily, runs pure-Rust
    /// parsing/IO without Ruby's GVL, and restores the source even if an error occurs.
    fn with_source_without_gvl<T, F>(&self, ruby: &Ruby, f: F) -> Result<T, Error>
    where
        F: FnOnce(&mut WorkbookSource) -> T,
    {
        if self.closed.get() {
            return Err(closed_err(ruby, "reader already closed"));
        }
        if self.busy.get() {
            return Err(oxcel_err(
                ruby,
                "reader is currently busy; open a separate Oxcel::Reader for concurrent or nested reads",
            ));
        }
        let mut guard = self.source.try_borrow_mut().map_err(|_| {
            oxcel_err(
                ruby,
                "reader is currently streaming; open a separate Oxcel::Reader for nested reads",
            )
        })?;
        let mut src = guard
            .take()
            .ok_or_else(|| closed_err(ruby, "reader already closed"))?;
        self.busy.set(true);
        let _busy_guard = BusyGuard(&self.busy);
        drop(guard);

        let (src, output) = without_gvl(move || {
            let out = f(&mut src);
            (src, out)
        });

        if !self.closed.get() {
            if let Ok(mut restore) = self.source.try_borrow_mut() {
                *restore = Some(src);
            }
        }
        Ok(output)
    }

    pub fn open(
        ruby: &Ruby,
        path: String,
        format: Option<String>,
        password: Option<String>,
    ) -> Result<Self, Error> {
        let source =
            without_gvl(move || open_path_pure(&path, format.as_deref(), password.as_deref()))
                .map_err(|e| map_open_err(ruby, e))?;
        Ok(Self::from_source(source))
    }

    pub fn open_bytes(
        ruby: &Ruby,
        bytes: RString,
        format: Option<String>,
        password: Option<String>,
    ) -> Result<Self, Error> {
        // SAFETY: `bytes` is a live Ruby String read while holding the GVL, and `.to_vec()`
        // copies the bytes immediately without calling back into Ruby or releasing the GVL.
        let data = unsafe { bytes.as_slice().to_vec() };
        let source =
            without_gvl(move || open_bytes_pure(data, format.as_deref(), password.as_deref()))
                .map_err(|e| map_open_err(ruby, e))?;
        Ok(Self::from_source(source))
    }

    pub fn close(&self) {
        self.closed.set(true);
        if let Ok(mut guard) = self.source.try_borrow_mut() {
            guard.take();
        }
    }

    pub fn is_closed(&self) -> bool {
        self.closed.get()
            || (!self.busy.get()
                && self
                    .source
                    .try_borrow()
                    .map(|guard| guard.is_none())
                    .unwrap_or(false))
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
        let sheet_name = name.clone();
        rb_self
            .with_source_without_gvl(ruby, move |src| src.dimensions(&sheet_name))?
            .map_err(|e| oxcel_err(ruby, format!("Failed to read sheet {name:?}: {e}")))
    }

    pub fn merged_regions(ruby: &Ruby, rb_self: &Self, name: String) -> Result<RArray, Error> {
        let sheet_name = name.clone();
        let dims = rb_self
            .with_source_without_gvl(ruby, move |src| src.merged_regions_raw(&sheet_name))?
            .map_err(|e| {
                oxcel_err(
                    ruby,
                    format!("Failed to read merged cells in {name:?}: {e}"),
                )
            })?;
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

    pub fn formulas(ruby: &Ruby, rb_self: &Self, name: String) -> Result<RHash, Error> {
        let sheet_name = name.clone();
        let range = rb_self
            .with_source_without_gvl(ruby, move |src| src.worksheet_formula(&sheet_name))?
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

    pub fn read_sheet(
        ruby: &Ruby,
        rb_self: &Self,
        name: String,
        coerce_integers: bool,
        expand_merged: bool,
    ) -> Result<RArray, Error> {
        let sheet_name = name.clone();
        let range = rb_self
            .with_source_without_gvl(ruby, move |src| {
                let mut range = src
                    .worksheet_range(&sheet_name)
                    .map_err(|e| format!("Failed to read sheet {sheet_name:?}: {e}"))?;
                if expand_merged {
                    let merged = src.merged_regions_raw(&sheet_name).map_err(|e| {
                        format!("Failed to read merged cells in {sheet_name:?}: {e}")
                    })?;
                    expand_range_merged(&mut range, &merged)?;
                }
                Ok::<Range<Data>, String>(range)
            })?
            .map_err(|msg| oxcel_err(ruby, msg))?;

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

    pub fn each_row(
        ruby: &Ruby,
        rb_self: &Self,
        name: String,
        coerce_integers: bool,
        skip_empty: bool,
        expand_merged: bool,
        preserve_leading_empty: bool,
    ) -> Result<Value, Error> {
        if !ruby.block_given() {
            return Err(Error::new(
                ruby.exception_arg_error(),
                "block is required for each_row",
            ));
        }

        let opts = StreamOptions {
            coerce_integers,
            skip_empty,
            expand_merged,
            preserve_leading_empty,
        };

        rb_self.with_source_mut(ruby, |src| {
            match src {
                WorkbookSource::File(Sheets::Xlsx(xlsx)) => {
                    stream_xlsx_rows(ruby, xlsx, &name, opts)?;
                    return Ok(ruby.qnil().as_value());
                }
                WorkbookSource::Memory(Sheets::Xlsx(xlsx)) => {
                    stream_xlsx_rows(ruby, xlsx, &name, opts)?;
                    return Ok(ruby.qnil().as_value());
                }
                WorkbookSource::File(Sheets::Xlsb(xlsb)) => {
                    stream_xlsb_rows(ruby, xlsb, &name, opts)?;
                    return Ok(ruby.qnil().as_value());
                }
                WorkbookSource::Memory(Sheets::Xlsb(xlsb)) => {
                    stream_xlsb_rows(ruby, xlsb, &name, opts)?;
                    return Ok(ruby.qnil().as_value());
                }
                _ => {}
            }

            let mut range = src
                .worksheet_range(&name)
                .map_err(|e| oxcel_err(ruby, format!("Failed to read sheet {name:?}: {e}")))?;
            if expand_merged {
                let merged = src.merged_regions_raw(&name).map_err(|e| {
                    oxcel_err(
                        ruby,
                        format!("Failed to read merged cells in {name:?}: {e}"),
                    )
                })?;
                expand_range_merged(&mut range, &merged).map_err(|msg| oxcel_err(ruby, msg))?;
            }

            let leading_cols = if preserve_leading_empty {
                range.start().map(|(_, c)| c as usize).unwrap_or(0)
            } else {
                0
            };

            if preserve_leading_empty && !skip_empty {
                if let Some((start_r, _)) = range.start() {
                    for _ in 0..start_r {
                        let _: Value = ruby.yield_value(ruby.ary_new())?;
                    }
                }
            }

            for row in range.rows() {
                if skip_empty && row.iter().all(|c| matches!(c, Data::Empty)) {
                    continue;
                }
                let rb_row = ruby.ary_new_capa(leading_cols + row.len());
                for _ in 0..leading_cols {
                    rb_row.push(ruby.qnil())?;
                }
                for cell in row {
                    rb_row.push(data_to_ruby(ruby, cell, coerce_integers)?)?;
                }
                let _: Value = ruby.yield_value(rb_row)?;
            }
            Ok(ruby.qnil().as_value())
        })
    }
}
