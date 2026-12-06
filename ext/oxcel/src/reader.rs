use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use calamine::{
    open_workbook_auto, open_workbook_auto_from_rs, open_workbook_from_rs, Data, DataRef,
    Dimensions, ExcelDateTime, Ods, Range, Reader, SheetType, SheetVisible, Sheets, Xls, Xlsb,
    Xlsx,
};
use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, Timelike};
use magnus::{prelude::*, DataTypeFunctions, Error, RArray, RClass, RHash, RString, Ruby, Value};
use zeroize::Zeroizing;

use crate::crypto::{maybe_decrypt, DecryptOutcome};
use crate::error::{cell_error_value, closed_err, file_err, oxcel_err};
use crate::gvl::{check_ints, without_gvl, without_gvl_checked};

const STREAM_INITIAL_CAPA_LIMIT: usize = 256;
const EXCEL_MAX_COL_COUNT: usize = 16_384;
const EXCEL_MAX_ROW_COUNT: u32 = 1_048_576;
const MAX_EXPANDED_MERGE_CELLS: u64 = 10_000_000;
const MAX_DENSE_RANGE_CELLS: u64 = 50_000_000;
const MAX_ZIP_ENTRIES: usize = 10_000;
const MAX_ZIP_ENTRY_UNCOMPRESSED: u64 = 256 * 1024 * 1024;
const MAX_ZIP_TOTAL_UNCOMPRESSED: u64 = 512 * 1024 * 1024;
const MAX_ZIP_RATIO_THRESHOLD_BYTES: u64 = 10 * 1024 * 1024;
const MAX_ZIP_COMPRESSION_RATIO: u64 = 200;
const MAX_OLE2_ENCRYPTED_FILE_BYTES: u64 = 528 * 1024 * 1024;

pub(crate) fn preflight_zip_check<R: Read + Seek>(reader: &mut R) -> Result<(), String> {
    let mut magic = [0u8; 4];
    let n = reader.read(&mut magic).unwrap_or(0);
    let _ = reader.seek(SeekFrom::Start(0));
    if n >= 4 && magic == [0xD0, 0xCF, 0x11, 0xE0] {
        return Ok(());
    }
    if let Ok(mut archive) = zip::ZipArchive::new(&mut *reader) {
        if archive.len() > MAX_ZIP_ENTRIES {
            return Err(format!(
                "ZIP archive exceeds safety limit of {MAX_ZIP_ENTRIES} entries"
            ));
        }
        let mut total_uncompressed = 0u64;
        for idx in 0..archive.len() {
            let (uncompressed, compressed) = {
                let Ok(entry) = archive.by_index_raw(idx) else {
                    continue;
                };
                (entry.size(), entry.compressed_size())
            };
            let effective_uncompressed = if compressed > 0 && uncompressed == 0 {
                let Ok(entry) = archive.by_index(idx) else {
                    continue;
                };
                let mut limited = entry.take(MAX_ZIP_ENTRY_UNCOMPRESSED.saturating_add(1));
                let mut sink = std::io::sink();
                let actual = std::io::copy(&mut limited, &mut sink)
                    .map_err(|e| format!("Failed to validate ZIP entry compression stream: {e}"))?;
                if actual > MAX_ZIP_ENTRY_UNCOMPRESSED {
                    return Err(format!(
                        "ZIP entry exceeds safety uncompressed size limit ({actual} bytes)"
                    ));
                }
                actual
            } else {
                uncompressed
            };
            if effective_uncompressed > MAX_ZIP_ENTRY_UNCOMPRESSED {
                return Err(format!(
                    "ZIP entry exceeds safety uncompressed size limit ({effective_uncompressed} bytes)"
                ));
            }
            if effective_uncompressed > MAX_ZIP_RATIO_THRESHOLD_BYTES
                && (compressed == 0
                    || effective_uncompressed / compressed > MAX_ZIP_COMPRESSION_RATIO)
            {
                return Err("ZIP entry exceeds safety compression ratio limit".to_string());
            }
            total_uncompressed = total_uncompressed
                .checked_add(effective_uncompressed)
                .ok_or_else(|| "ZIP archive total uncompressed size overflow".to_string())?;
            if total_uncompressed > MAX_ZIP_TOTAL_UNCOMPRESSED {
                return Err(format!(
                    "ZIP archive exceeds safety total uncompressed size limit ({total_uncompressed} bytes)"
                ));
            }
        }
    }
    let _ = reader.seek(SeekFrom::Start(0));
    Ok(())
}

#[derive(Clone)]
pub(crate) struct SharedBytes(Arc<Vec<u8>>);

impl SharedBytes {
    fn as_slice(&self) -> &[u8] {
        &self.0
    }
}

impl AsRef<[u8]> for SharedBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

pub(crate) enum WorkbookSource {
    File(Sheets<BufReader<File>>),
    Memory(Sheets<Cursor<SharedBytes>>, usize),
}

impl WorkbookSource {
    fn mem_bytes(&self) -> usize {
        match self {
            WorkbookSource::File(_) => 0,
            WorkbookSource::Memory(_, len) => *len,
        }
    }

    fn sheet_names(&self) -> Vec<String> {
        match self {
            WorkbookSource::File(s) => s.sheet_names().to_vec(),
            WorkbookSource::Memory(s, _) => s.sheet_names().to_vec(),
        }
    }

    fn sheets_metadata(&self) -> &[calamine::Sheet] {
        match self {
            WorkbookSource::File(s) => s.sheets_metadata(),
            WorkbookSource::Memory(s, _) => s.sheets_metadata(),
        }
    }

    fn worksheet_range(&mut self, name: &str) -> Result<Range<Data>, calamine::Error> {
        match self {
            WorkbookSource::File(s) => s.worksheet_range(name),
            WorkbookSource::Memory(s, _) => s.worksheet_range(name),
        }
    }

    fn worksheet_formula(&mut self, name: &str) -> Result<Range<String>, calamine::Error> {
        match self {
            WorkbookSource::File(s) => s.worksheet_formula(name),
            WorkbookSource::Memory(s, _) => s.worksheet_formula(name),
        }
    }

    fn merged_regions_raw(&mut self, name: &str) -> Result<Vec<Dimensions>, calamine::Error> {
        let mut regions = match self {
            WorkbookSource::File(Sheets::Xlsx(x)) => x
                .merge_cells_by_sheet_name(name)
                .map_err(calamine::Error::Xlsx)?,
            WorkbookSource::Memory(Sheets::Xlsx(x), _) => x
                .merge_cells_by_sheet_name(name)
                .map_err(calamine::Error::Xlsx)?,
            WorkbookSource::File(Sheets::Xlsb(x)) => x
                .merge_cells_by_sheet_name(name)
                .map_err(calamine::Error::Xlsb)?,
            WorkbookSource::Memory(Sheets::Xlsb(x), _) => x
                .merge_cells_by_sheet_name(name)
                .map_err(calamine::Error::Xlsb)?,
            WorkbookSource::File(Sheets::Xls(x)) => x
                .merge_cells_by_sheet_name(name)
                .map_err(calamine::Error::Xls)?,
            WorkbookSource::Memory(Sheets::Xls(x), _) => x
                .merge_cells_by_sheet_name(name)
                .map_err(calamine::Error::Xls)?,
            _ => {
                if self.sheet_names().iter().any(|s| s == name) {
                    Vec::new()
                } else {
                    return Err(calamine::Error::Msg("Worksheet not found"));
                }
            }
        };
        for d in &mut regions {
            if d.start.0 > d.end.0 {
                std::mem::swap(&mut d.start.0, &mut d.end.0);
            }
            if d.start.1 > d.end.1 {
                std::mem::swap(&mut d.start.1, &mut d.end.1);
            }
        }
        Ok(regions)
    }

    /// Computes `(rows, cols)` in O(1) time/memory for XLSX and XLSB sheets that declare
    /// non-trivial `<dimension>` / `BrtWsDim` headers, falling back safely to full range
    /// inspection only when headers are missing, ambiguous `(0,0)..(0,0)`, or on XLS/ODS.
    fn dimensions(&mut self, name: &str) -> Result<(usize, usize), calamine::Error> {
        match self {
            WorkbookSource::File(Sheets::Xlsx(x)) => xlsx_dimensions(x, name),
            WorkbookSource::Memory(Sheets::Xlsx(x), _) => xlsx_dimensions(x, name),
            WorkbookSource::File(Sheets::Xlsb(x)) => xlsb_dimensions(x, name),
            WorkbookSource::Memory(Sheets::Xlsb(x), _) => xlsb_dimensions(x, name),
            _ => {
                let range = self.worksheet_range(name)?;
                Ok((range.height(), range.width()))
            }
        }
    }

    fn check_dense_range_limit(&mut self, name: &str) -> Result<(), String> {
        let dims = match self {
            WorkbookSource::File(Sheets::Xlsx(x)) => match x.worksheet_cells_reader(name) {
                Ok(r) => Some(r.dimensions()),
                Err(_) => None,
            },
            WorkbookSource::Memory(Sheets::Xlsx(x), _) => match x.worksheet_cells_reader(name) {
                Ok(r) => Some(r.dimensions()),
                Err(_) => None,
            },
            WorkbookSource::File(Sheets::Xlsb(x)) => match x.worksheet_cells_reader(name) {
                Ok(r) => Some(r.dimensions()),
                Err(_) => None,
            },
            WorkbookSource::Memory(Sheets::Xlsb(x), _) => match x.worksheet_cells_reader(name) {
                Ok(r) => Some(r.dimensions()),
                Err(_) => None,
            },
            _ => None,
        };
        if let Some(d) = dims {
            if dims_valid(d) {
                let rows = u64::from(d.end.0 - d.start.0) + 1;
                let cols = u64::from(d.end.1 - d.start.1) + 1;
                if rows.saturating_mul(cols) > MAX_DENSE_RANGE_CELLS {
                    return Err(format!(
                        "Sheet {name:?} dimensions ({rows}x{cols}) exceed safety limit of {MAX_DENSE_RANGE_CELLS} cells for dense read; use each_row for streaming"
                    ));
                }
            }
        }
        Ok(())
    }
}

fn dims_valid(dims: Dimensions) -> bool {
    dims.end.0 >= dims.start.0
        && dims.end.1 >= dims.start.1
        && (dims.start != (0, 0) || dims.end != (0, 0))
        && dims.end.0 < EXCEL_MAX_ROW_COUNT
        && (dims.end.1 as usize) < EXCEL_MAX_COL_COUNT
}

fn xlsx_dimensions<RS: Read + Seek>(
    xlsx: &mut Xlsx<RS>,
    name: &str,
) -> Result<(usize, usize), calamine::Error> {
    {
        let mut cells = match xlsx.worksheet_cells_reader(name) {
            Ok(reader) => reader,
            Err(calamine::XlsxError::NotAWorksheet(_)) => return Ok((0, 0)),
            Err(e) => return Err(calamine::Error::Xlsx(e)),
        };
        let dims = cells.dimensions();
        if dims_valid(dims) {
            let rows = usize::try_from(u64::from(dims.end.0 - dims.start.0) + 1).unwrap_or(0);
            let cols = usize::try_from(u64::from(dims.end.1 - dims.start.1) + 1).unwrap_or(0);
            return Ok((rows, cols));
        }
        if cells.next_cell().map_err(calamine::Error::Xlsx)?.is_none() {
            return Ok((0, 0));
        }
    }
    let range = xlsx.worksheet_range(name).map_err(calamine::Error::Xlsx)?;
    Ok((range.height(), range.width()))
}

fn is_non_worksheet(metadata: &[calamine::Sheet], name: &str) -> bool {
    metadata
        .iter()
        .find(|s| s.name == name)
        .is_some_and(|s| s.typ != SheetType::WorkSheet)
}

fn xlsb_dimensions<RS: Read + Seek>(
    xlsb: &mut Xlsb<RS>,
    name: &str,
) -> Result<(usize, usize), calamine::Error> {
    if is_non_worksheet(xlsb.sheets_metadata(), name) {
        return Ok((0, 0));
    }
    {
        let mut cells = xlsb
            .worksheet_cells_reader(name)
            .map_err(calamine::Error::Xlsb)?;
        let dims = cells.dimensions();
        if dims_valid(dims) {
            let rows = usize::try_from(u64::from(dims.end.0 - dims.start.0) + 1).unwrap_or(0);
            let cols = usize::try_from(u64::from(dims.end.1 - dims.start.1) + 1).unwrap_or(0);
            return Ok((rows, cols));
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

#[derive(magnus::TypedData)]
#[magnus(class = "Oxcel::NativeReader", free_immediately, size)]
pub struct NativeReader {
    cached_sheet_names: Vec<String>,
    mem_bytes: Cell<usize>,
    closed: Cell<bool>,
    busy: Cell<bool>,
    source: RefCell<Option<WorkbookSource>>,
}

impl DataTypeFunctions for NativeReader {
    fn size(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.mem_bytes.get()
            + self
                .cached_sheet_names
                .iter()
                .map(String::capacity)
                .sum::<usize>()
    }
}

fn date_new_gregorian(
    ruby: &Ruby,
    year: i32,
    month: u32,
    day: u32,
) -> Result<Option<Value>, Error> {
    if let Ok(date_cls) = ruby.class_object().const_get::<_, RClass>("Date") {
        let val = if let Ok(gregorian) = date_cls.const_get::<_, Value>("GREGORIAN") {
            date_cls.funcall("new", (year, month, day, gregorian))?
        } else {
            date_cls.funcall("new", (year, month, day))?
        };
        return Ok(Some(val));
    }
    Ok(None)
}

fn ndt_to_ruby(ruby: &Ruby, ndt: NaiveDateTime, is_pure_date: bool) -> Result<Value, Error> {
    if is_pure_date {
        if let Some(val) = date_new_gregorian(ruby, ndt.year(), ndt.month(), ndt.day())? {
            return Ok(val);
        }
    }
    let time_cls = ruby.class_time();
    let usec = (ndt.nanosecond() / 1_000).min(999_999);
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
}

fn excel_datetime_to_ruby(ruby: &Ruby, dt: &ExcelDateTime) -> Result<Value, Error> {
    let serial = dt.as_f64();
    if dt.is_duration() || !serial.is_finite() || !(0.0..2_958_466.0).contains(&serial) {
        return Ok(ruby.float_from_f64(serial).as_value());
    }
    if let Some(ndt) = dt.as_datetime() {
        if !(1899..=9999).contains(&ndt.year()) {
            return Ok(ruby.float_from_f64(serial).as_value());
        }
        let is_pure_date = ndt.year() >= 1900
            && serial.fract() == 0.0
            && ndt.hour() == 0
            && ndt.minute() == 0
            && ndt.second() == 0
            && ndt.nanosecond() == 0;
        ndt_to_ruby(ruby, ndt, is_pure_date)
    } else {
        Ok(ruby.float_from_f64(serial).as_value())
    }
}

fn iso_datetime_to_ruby(ruby: &Ruby, raw: &str) -> Result<Value, Error> {
    let trimmed = raw.trim();
    if let Ok(d) = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") {
        if (1..=9999).contains(&d.year()) {
            if let Some(val) = date_new_gregorian(ruby, d.year(), d.month(), d.day())? {
                return Ok(val);
            }
        }
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        let ndt = dt.naive_utc();
        if (1..=9999).contains(&ndt.year()) {
            return ndt_to_ruby(ruby, ndt, false);
        }
    }
    for tz_fmt in [
        "%Y-%m-%dT%H:%M:%S%.f%#z",
        "%Y-%m-%d %H:%M:%S%.f%#z",
        "%Y-%m-%dT%H:%M:%S%#z",
        "%Y-%m-%d %H:%M:%S%#z",
        "%Y-%m-%dT%H:%M%#z",
        "%Y-%m-%d %H:%M%#z",
    ] {
        if let Ok(dt) = DateTime::parse_from_str(trimmed, tz_fmt) {
            let ndt = dt.naive_utc();
            if (1..=9999).contains(&ndt.year()) {
                return ndt_to_ruby(ruby, ndt, false);
            }
        }
    }
    let clean = trimmed
        .strip_suffix('Z')
        .or_else(|| trimmed.strip_suffix('z'))
        .unwrap_or(trimmed);
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(clean, fmt) {
            if (1..=9999).contains(&ndt.year()) {
                return ndt_to_ruby(ruby, ndt, false);
            }
        }
    }
    Ok(ruby.str_new(raw).as_value())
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
        Data::Int(i) => Ok(if coerce_integers {
            ruby.integer_from_i64(*i).as_value()
        } else {
            ruby.float_from_f64(*i as f64).as_value()
        }),
        Data::Float(f) => Ok(float_to_ruby(ruby, *f, coerce_integers)),
        Data::Bool(b) => Ok(if *b {
            ruby.qtrue().as_value()
        } else {
            ruby.qfalse().as_value()
        }),
        Data::DateTime(dt) => excel_datetime_to_ruby(ruby, dt),
        Data::DateTimeIso(s) => iso_datetime_to_ruby(ruby, s),
        Data::DurationIso(s) => Ok(ruby.str_new(s).as_value()),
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
        DataRef::Int(i) => Ok(if coerce_integers {
            ruby.integer_from_i64(*i).as_value()
        } else {
            ruby.float_from_f64(*i as f64).as_value()
        }),
        DataRef::Float(f) => Ok(float_to_ruby(ruby, *f, coerce_integers)),
        DataRef::Bool(b) => Ok(if *b {
            ruby.qtrue().as_value()
        } else {
            ruby.qfalse().as_value()
        }),
        DataRef::DateTime(dt) => excel_datetime_to_ruby(ruby, dt),
        DataRef::DateTimeIso(s) => iso_datetime_to_ruby(ruby, s),
        DataRef::DurationIso(s) => Ok(ruby.str_new(s).as_value()),
        DataRef::Error(e) => cell_error_value(ruby, &e.to_string()),
    }
}

/// Tracks merged-cell anchor values using owned Rust `Data` (never Ruby `Value`s) so
/// merged-range expansion stays 100% GC-safe under streaming and `GC.stress = true`.
/// Uses a row-ordered sweep line (`O(1)` anchor lookup, `O(active)` per row) and prunes
/// completed merge anchors in O(1) via reference counts as streaming advances.
struct MergeTracker {
    regions: Vec<Dimensions>,
    anchor_coords: HashSet<(u32, u32)>,
    anchor_refcounts: HashMap<(u32, u32), usize>,
    anchors: HashMap<(u32, u32), Data>,
    active: Vec<Dimensions>,
    next_region_idx: usize,
}

impl MergeTracker {
    fn new(mut regions: Vec<Dimensions>) -> Result<Self, String> {
        for d in &mut regions {
            if d.start.0 > d.end.0 {
                std::mem::swap(&mut d.start.0, &mut d.end.0);
            }
            if d.start.1 > d.end.1 {
                std::mem::swap(&mut d.start.1, &mut d.end.1);
            }
        }
        regions.sort_unstable_by_key(|d| (d.start.0, d.start.1, d.end.0, d.end.1));
        regions.dedup();
        let mut total_cells: u64 = 0;
        let mut anchor_refcounts: HashMap<(u32, u32), usize> = HashMap::new();
        for d in &regions {
            let rows = u64::from(d.end.0 - d.start.0).saturating_add(1);
            let cols = u64::from(d.end.1 - d.start.1).saturating_add(1);
            let region_cells = rows.saturating_mul(cols);
            total_cells = total_cells.saturating_add(region_cells);
            if region_cells > MAX_EXPANDED_MERGE_CELLS || total_cells > MAX_EXPANDED_MERGE_CELLS {
                return Err(format!(
                    "merged regions exceed safety expansion limit ({MAX_EXPANDED_MERGE_CELLS} cells)"
                ));
            }
            *anchor_refcounts.entry(d.start).or_insert(0) += 1;
        }
        let anchor_coords: HashSet<(u32, u32)> = anchor_refcounts.keys().copied().collect();
        Ok(Self {
            regions,
            anchor_coords,
            anchor_refcounts,
            anchors: HashMap::new(),
            active: Vec::new(),
            next_region_idx: 0,
        })
    }

    fn record_if_anchor(&mut self, r: u32, c: u32, val: &DataRef<'_>) {
        if self.anchor_coords.contains(&(r, c)) && !matches!(val, DataRef::Empty) {
            self.anchors.insert((r, c), Data::from(val.clone()));
        }
    }

    fn decrement_anchor(&mut self, start: (u32, u32)) {
        if let Some(count) = self.anchor_refcounts.get_mut(&start) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.anchor_refcounts.remove(&start);
                self.anchors.remove(&start);
            }
        }
    }

    fn advance_to_row(&mut self, row_idx: u32) {
        let mut i = 0;
        while i < self.active.len() {
            if self.active[i].end.0 < row_idx {
                let expired = self.active.swap_remove(i);
                self.decrement_anchor(expired.start);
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
                self.decrement_anchor(region.start);
            }
        }
    }

    fn active_max_end_row(&self) -> Option<u32> {
        self.active
            .iter()
            .filter(|d| self.anchors.contains_key(&d.start))
            .map(|d| d.end.0)
            .max()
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
                if (col as usize) >= EXCEL_MAX_COL_COUNT {
                    return Err(oxcel_err(
                        ruby,
                        format!(
                            "merged cell column index {col} exceeds Excel maximum ({EXCEL_MAX_COL_COUNT})"
                        ),
                    ));
                }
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
    closed: &Cell<bool>,
) -> Result<(), Error>
where
    I: FnMut() -> Result<Option<calamine::Cell<DataRef<'a>>>, E>,
    E: std::fmt::Display,
{
    let has_valid_dims = dims_valid(dims);
    let start_col = if opts.preserve_leading_empty {
        0
    } else {
        dims.start.1
    };
    let initial_capa = if has_valid_dims {
        (dims.end.1.saturating_sub(start_col).saturating_add(1) as usize)
            .min(STREAM_INITIAL_CAPA_LIMIT)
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
        if closed.get() {
            return Err(closed_err(ruby, "reader already closed"));
        }
        if matches!(cell.get_value(), DataRef::Empty) {
            continue;
        }
        let (r, c) = cell.get_position();
        if let Some(prev_r) = current_row_idx {
            if r < prev_r {
                return Err(oxcel_err(
                    ruby,
                    format!("out-of-order row {r} after row {prev_r} in sheet {name:?}"),
                ));
            }
        }

        match current_row_idx {
            None => {
                if r >= EXCEL_MAX_ROW_COUNT {
                    return Err(oxcel_err(
                        ruby,
                        format!("cell row index {r} exceeds Excel maximum ({EXCEL_MAX_ROW_COUNT})"),
                    ));
                }
                if opts.preserve_leading_empty && !opts.skip_empty && r > 0 {
                    for _ in 0..r {
                        if closed.get() {
                            return Err(closed_err(ruby, "reader already closed"));
                        }
                        let _: Value = ruby.yield_value(ruby.ary_new())?;
                        if closed.get() {
                            return Err(closed_err(ruby, "reader already closed"));
                        }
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
                        if closed.get() {
                            return Err(closed_err(ruby, "reader already closed"));
                        }
                        let _: Value = ruby.yield_value(rb_row)?;
                        if closed.get() {
                            return Err(closed_err(ruby, "reader already closed"));
                        }
                    }
                }

                if r >= EXCEL_MAX_ROW_COUNT {
                    return Err(oxcel_err(
                        ruby,
                        format!("cell row index {r} exceeds Excel maximum ({EXCEL_MAX_ROW_COUNT})"),
                    ));
                }

                if let Some(next_r) = prev_r.checked_add(1) {
                    if r > next_r {
                        let blank_width = observed_max_cols.min(EXCEL_MAX_COL_COUNT);
                        for gap_r in next_r..r {
                            if closed.get() {
                                return Err(closed_err(ruby, "reader already closed"));
                            }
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
                                if closed.get() {
                                    return Err(closed_err(ruby, "reader already closed"));
                                }
                            }
                        }
                    }
                }

                current_row_idx = Some(r);
                current_row = Some(ruby.ary_new_capa(initial_capa));
                current_row_has_non_nil = false;
            }
            _ => {}
        }

        if (c as usize) >= EXCEL_MAX_COL_COUNT {
            return Err(oxcel_err(
                ruby,
                format!("cell column index {c} exceeds Excel maximum ({EXCEL_MAX_COL_COUNT})"),
            ));
        }
        if c < start_col {
            return Err(oxcel_err(
                ruby,
                format!(
                    "cell column index {c} precedes sheet starting column {start_col} in sheet {name:?}"
                ),
            ));
        }
        let rel_col = (c - start_col) as usize;
        if let Some(ref mut tracker) = merge_tracker {
            tracker.record_if_anchor(r, c, cell.get_value());
        }
        let val = data_ref_to_ruby(ruby, cell.get_value(), opts.coerce_integers)?;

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
            if closed.get() {
                return Err(closed_err(ruby, "reader already closed"));
            }
            let _: Value = ruby.yield_value(rb_row)?;
            if closed.get() {
                return Err(closed_err(ruby, "reader already closed"));
            }
        }

        if let Some(ref mut tracker) = merge_tracker {
            if let Some(tail_end) = tracker.active_max_end_row() {
                if tail_end > last_r {
                    let capped_tail = tail_end.min(EXCEL_MAX_ROW_COUNT - 1);
                    let blank_width = observed_max_cols.min(EXCEL_MAX_COL_COUNT);
                    if let Some(tail_start) = last_r.checked_add(1) {
                        for tail_r in tail_start..=capped_tail {
                            if closed.get() {
                                return Err(closed_err(ruby, "reader already closed"));
                            }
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
                                if closed.get() {
                                    return Err(closed_err(ruby, "reader already closed"));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    Ok(())
}

fn resolve_stream_start_col_xlsx<RS: Read + Seek>(
    xlsx: &mut Xlsx<RS>,
    name: &str,
    preserve_leading_empty: bool,
) -> Result<Option<Dimensions>, String> {
    let mut dims = {
        let reader = match xlsx.worksheet_cells_reader(name) {
            Ok(r) => r,
            Err(calamine::XlsxError::NotAWorksheet(_)) => return Ok(None),
            Err(e) => return Err(format!("Failed to stream sheet {name:?}: {e}")),
        };
        reader.dimensions()
    };

    if !preserve_leading_empty {
        if !dims_valid(dims) {
            dims.start.1 = 0;
        } else if dims.start.1 > 0 {
            let mut scan = xlsx
                .worksheet_cells_reader(name)
                .map_err(|e| format!("Failed to stream sheet {name:?}: {e}"))?;
            let mut min_col = dims.start.1;
            while let Some(cell) = scan
                .next_cell()
                .map_err(|e| format!("Failed reading cell in sheet {name:?}: {e}"))?
            {
                if matches!(cell.get_value(), DataRef::Empty) {
                    continue;
                }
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
    }

    Ok(Some(dims))
}

fn resolve_stream_start_col_xlsb<RS: Read + Seek>(
    xlsb: &mut Xlsb<RS>,
    name: &str,
    preserve_leading_empty: bool,
) -> Result<Option<Dimensions>, String> {
    if is_non_worksheet(xlsb.sheets_metadata(), name) {
        return Ok(None);
    }
    let mut dims = {
        let reader = xlsb
            .worksheet_cells_reader(name)
            .map_err(|e| format!("Failed to stream sheet {name:?}: {e}"))?;
        reader.dimensions()
    };

    if !preserve_leading_empty {
        if !dims_valid(dims) {
            dims.start.1 = 0;
        } else if dims.start.1 > 0 {
            let mut scan = xlsb
                .worksheet_cells_reader(name)
                .map_err(|e| format!("Failed to stream sheet {name:?}: {e}"))?;
            let mut min_col = dims.start.1;
            while let Some(cell) = scan
                .next_cell()
                .map_err(|e| format!("Failed reading cell in sheet {name:?}: {e}"))?
            {
                if matches!(cell.get_value(), DataRef::Empty) {
                    continue;
                }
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
    }

    Ok(Some(dims))
}

fn stream_xlsx_rows<RS: Read + Seek>(
    ruby: &Ruby,
    xlsx: &mut Xlsx<RS>,
    name: &str,
    dims: Dimensions,
    opts: StreamOptions,
    closed: &Cell<bool>,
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

    let mut reader = xlsx
        .worksheet_cells_reader(name)
        .map_err(|e| oxcel_err(ruby, format!("Failed to stream sheet {name:?}: {e}")))?;

    stream_cells(
        ruby,
        name,
        dims,
        || reader.next_cell(),
        opts,
        merge_tracker,
        closed,
    )
}

fn stream_xlsb_rows<RS: Read + Seek>(
    ruby: &Ruby,
    xlsb: &mut Xlsb<RS>,
    name: &str,
    dims: Dimensions,
    opts: StreamOptions,
    closed: &Cell<bool>,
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

    let mut reader = xlsb
        .worksheet_cells_reader(name)
        .map_err(|e| oxcel_err(ruby, format!("Failed to stream sheet {name:?}: {e}")))?;

    stream_cells(
        ruby,
        name,
        dims,
        || reader.next_cell(),
        opts,
        merge_tracker,
        closed,
    )
}

pub(crate) enum OpenError {
    UnsupportedFormat(String),
    IoOrFormat(String),
}

fn open_typed_rs_pure<RS: Read + Seek>(data: RS, fmt: &str) -> Result<Sheets<RS>, OpenError> {
    let normalized = fmt.trim().trim_start_matches('.').to_ascii_lowercase();
    let result = match normalized.as_str() {
        "xlsx" | "xlsm" | "xlam" => open_workbook_from_rs::<Xlsx<RS>, RS>(data)
            .map(Sheets::Xlsx)
            .map_err(calamine::Error::Xlsx),
        "xls" | "xla" => open_workbook_from_rs::<Xls<RS>, RS>(data)
            .map(Sheets::Xls)
            .map_err(calamine::Error::Xls),
        "xlsb" => open_workbook_from_rs::<Xlsb<RS>, RS>(data)
            .map(Sheets::Xlsb)
            .map_err(calamine::Error::Xlsb),
        "ods" => open_workbook_from_rs::<Ods<RS>, RS>(data)
            .map(Sheets::Ods)
            .map_err(calamine::Error::Ods),
        _ => {
            return Err(OpenError::UnsupportedFormat(format!(
                "unsupported format: {fmt:?} (expected :xlsx, :xlsm, :xlsb, :xls, :ods)"
            )));
        }
    };
    result.map_err(|e| OpenError::IoOrFormat(format!("Failed to open workbook: {e}")))
}

fn is_ole2_encrypted_file(path: &Path) -> bool {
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
    if file.seek(SeekFrom::Start(0)).is_err() {
        return false;
    }
    let Ok(comp) = cfb::CompoundFile::open(BufReader::new(file)) else {
        return false;
    };
    comp.is_stream("EncryptionInfo") && comp.is_stream("EncryptedPackage")
}

fn open_path_pure(
    path: &Path,
    format: Option<&str>,
    password: Option<&str>,
) -> Result<WorkbookSource, OpenError> {
    if is_ole2_encrypted_file(path) {
        if password.is_none() {
            return Err(OpenError::IoOrFormat(
                "Workbook is password-protected; pass password: to open it".to_string(),
            ));
        }
        let file_len = std::fs::metadata(path)
            .map_err(|e| OpenError::IoOrFormat(format!("Failed to open file {path:?}: {e}")))?
            .len();
        if file_len > MAX_OLE2_ENCRYPTED_FILE_BYTES {
            return Err(OpenError::IoOrFormat(
                "Encrypted workbook file exceeds safety size limit".to_string(),
            ));
        }
        let raw = std::fs::read(path)
            .map_err(|e| OpenError::IoOrFormat(format!("Failed to open file {path:?}: {e}")))?;
        return open_bytes_pure(raw, format, password);
    }

    if let Ok(mut check_file) = File::open(path) {
        preflight_zip_check(&mut check_file).map_err(OpenError::IoOrFormat)?;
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
            let mut last_fallback_err: Option<String> = None;
            if let Ok(mut file) = File::open(path) {
                let mut magic = [0u8; 8];
                if file.read(&mut magic).is_ok() {
                    let candidates: &[&str] = if magic.starts_with(b"PK\x03\x04") {
                        &["xlsx", "xlsb", "ods"]
                    } else if magic.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
                        &["xls"]
                    } else {
                        &[]
                    };
                    for &fmt in candidates {
                        if let Ok(f2) = File::open(path) {
                            match open_typed_rs_pure(BufReader::new(f2), fmt) {
                                Ok(sheets) => return Ok(WorkbookSource::File(sheets)),
                                Err(OpenError::IoOrFormat(msg)) => {
                                    if last_fallback_err.is_none() {
                                        last_fallback_err = Some(msg);
                                    }
                                }
                                Err(OpenError::UnsupportedFormat(_)) => {}
                            }
                        }
                    }
                }
            }
            if let Some(fb_err) = last_fallback_err {
                return Err(OpenError::IoOrFormat(format!(
                    "Failed to open workbook {path:?}: {fb_err}"
                )));
            }
            Err(OpenError::IoOrFormat(format!(
                "Failed to open workbook {path:?}: {first_err}"
            )))
        }
    }
}

pub(crate) fn open_bytes_pure(
    data: Vec<u8>,
    format: Option<&str>,
    password: Option<&str>,
) -> Result<WorkbookSource, OpenError> {
    let resolved_data = match maybe_decrypt(&data, password) {
        Ok(DecryptOutcome::NotEncrypted) => data,
        Ok(DecryptOutcome::Decrypted(plain)) => plain,
        Err(msg) => return Err(OpenError::IoOrFormat(msg)),
    };
    let mem_len = resolved_data.len();
    let shared = SharedBytes(Arc::new(resolved_data));
    {
        let mut cursor = Cursor::new(shared.clone());
        preflight_zip_check(&mut cursor).map_err(OpenError::IoOrFormat)?;
    }
    let sheets = match format {
        Some(fmt) => open_typed_rs_pure(Cursor::new(shared), fmt)?,
        None => {
            let candidates: &[&str] = if shared.as_slice().starts_with(b"PK\x03\x04") {
                &["xlsx", "xlsb", "ods"]
            } else if shared.as_slice().starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
                &["xls"]
            } else {
                &[]
            };
            let mut opened = None;
            let mut first_err: Option<String> = None;
            for &fmt in candidates {
                match open_typed_rs_pure(Cursor::new(shared.clone()), fmt) {
                    Ok(s) => {
                        opened = Some(s);
                        break;
                    }
                    Err(OpenError::IoOrFormat(msg)) => {
                        if first_err.is_none() {
                            first_err = Some(msg);
                        }
                    }
                    Err(OpenError::UnsupportedFormat(_)) => {}
                }
            }
            if let Some(s) = opened {
                s
            } else {
                open_workbook_auto_from_rs(Cursor::new(shared)).map_err(|e| {
                    let msg = first_err.unwrap_or_else(|| e.to_string());
                    OpenError::IoOrFormat(format!("Failed to open workbook from bytes: {msg}"))
                })?
            }
        }
    };
    Ok(WorkbookSource::Memory(sheets, mem_len))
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

    let mut unique_merged: Vec<Dimensions> = merged.to_vec();
    for d in &mut unique_merged {
        if d.start.0 > d.end.0 {
            std::mem::swap(&mut d.start.0, &mut d.end.0);
        }
        if d.start.1 > d.end.1 {
            std::mem::swap(&mut d.start.1, &mut d.end.1);
        }
    }
    unique_merged.sort_unstable_by_key(|d| (d.start.0, d.start.1, d.end.0, d.end.1));
    unique_merged.dedup();

    let mut target_end_r = end_r;
    let mut target_end_c = end_c;
    let mut total_expanded: u64 = 0;
    let mut snapshot: Vec<(Dimensions, Data)> = Vec::new();
    for d in &unique_merged {
        let Some(anchor_val) = range.get_value(d.start) else {
            continue;
        };
        if matches!(anchor_val, Data::Empty) {
            continue;
        }
        let merge_rows = u64::from(d.end.0 - d.start.0).saturating_add(1);
        let merge_cols = u64::from(d.end.1 - d.start.1).saturating_add(1);
        let region_cells = merge_rows.saturating_mul(merge_cols);
        total_expanded = total_expanded.saturating_add(region_cells);
        if region_cells > MAX_EXPANDED_MERGE_CELLS || total_expanded > MAX_EXPANDED_MERGE_CELLS {
            return Err(format!(
                "merged regions exceed safety expansion limit ({MAX_EXPANDED_MERGE_CELLS} cells)"
            ));
        }
        let capped_r = d.end.0.min(EXCEL_MAX_ROW_COUNT - 1);
        let capped_c = d
            .end
            .1
            .min(u32::try_from(EXCEL_MAX_COL_COUNT - 1).unwrap_or(16_383));
        target_end_r = target_end_r.max(capped_r);
        target_end_c = target_end_c.max(capped_c);
        snapshot.push((*d, anchor_val.clone()));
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

    for (d, anchor_val) in snapshot {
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
        let mem_bytes = source.mem_bytes();
        Self {
            cached_sheet_names,
            mem_bytes: Cell::new(mem_bytes),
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
        struct CloseOnDrop<'a> {
            closed: &'a Cell<bool>,
            guard: std::cell::RefMut<'a, Option<WorkbookSource>>,
        }
        impl Drop for CloseOnDrop<'_> {
            fn drop(&mut self) {
                if self.closed.get() {
                    self.guard.take();
                }
            }
        }

        if self.closed.get() {
            return Err(closed_err(ruby, "reader already closed"));
        }
        if self.busy.get() {
            return Err(oxcel_err(
                ruby,
                "reader is currently streaming; open a separate Oxcel::Reader for nested reads",
            ));
        }
        let guard = self.source.try_borrow_mut().map_err(|_| {
            oxcel_err(
                ruby,
                "reader is currently streaming; open a separate Oxcel::Reader for nested reads",
            )
        })?;
        let mut scoped = CloseOnDrop {
            closed: &self.closed,
            guard,
        };
        let src = scoped
            .guard
            .as_mut()
            .ok_or_else(|| closed_err(ruby, "reader already closed"))?;
        f(src)
    }

    /// Takes ownership of the underlying `WorkbookSource` temporarily, runs pure-Rust
    /// parsing/IO without Ruby's GVL, and restores the source even if an error occurs.
    fn with_source_without_gvl<T, F>(&self, ruby: &Ruby, f: F) -> Result<T, Error>
    where
        F: FnOnce(&mut WorkbookSource) -> T + Send,
        T: Send,
    {
        struct UnwindCloseGuard<'a> {
            closed: &'a Cell<bool>,
            mem_bytes: &'a Cell<usize>,
            restored: bool,
        }
        impl Drop for UnwindCloseGuard<'_> {
            fn drop(&mut self) {
                if !self.restored {
                    self.closed.set(true);
                    self.mem_bytes.set(0);
                }
            }
        }

        if self.closed.get() {
            return Err(closed_err(ruby, "reader already closed"));
        }
        if self.busy.get() {
            return Err(oxcel_err(
                ruby,
                "reader is currently busy; open a separate Oxcel::Reader for concurrent or nested reads",
            ));
        }
        check_ints(ruby)?;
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
        let mut unwind_guard = UnwindCloseGuard {
            closed: &self.closed,
            mem_bytes: &self.mem_bytes,
            restored: false,
        };
        drop(guard);

        let (src, output) = without_gvl(move || {
            let out = f(&mut src);
            (src, out)
        });

        if self.closed.get() {
            self.mem_bytes.set(0);
            return Err(closed_err(ruby, "reader already closed"));
        }
        if let Ok(mut restore) = self.source.try_borrow_mut() {
            *restore = Some(src);
            unwind_guard.restored = true;
        }
        Ok(output)
    }

    pub fn open(
        ruby: &Ruby,
        path: PathBuf,
        format: Option<String>,
        password: Option<String>,
    ) -> Result<Self, Error> {
        let pw = password.map(Zeroizing::new);
        let source = without_gvl_checked(ruby, move || {
            open_path_pure(&path, format.as_deref(), pw.as_deref().map(String::as_str))
        })?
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
        let pw = password.map(Zeroizing::new);
        let source = without_gvl_checked(ruby, move || {
            open_bytes_pure(data, format.as_deref(), pw.as_deref().map(String::as_str))
        })?
        .map_err(|e| map_open_err(ruby, e))?;
        Ok(Self::from_source(source))
    }

    pub fn close(&self) {
        self.closed.set(true);
        self.mem_bytes.set(0);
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
            .with_source_without_gvl(ruby, move |src| {
                src.check_dense_range_limit(&sheet_name)?;
                src.worksheet_formula(&sheet_name)
                    .map_err(|e| format!("Failed to read formulas in {sheet_name:?}: {e}"))
            })?
            .map_err(|msg| oxcel_err(ruby, msg))?;

        let (start_r, start_c) = range.start().unwrap_or((0, 0));
        let out = ruby.hash_new();
        for (r, c, formula) in range.used_cells() {
            if !formula.is_empty() {
                let coord = ruby.ary_new_capa(2);
                coord.push(u64::from(start_r).saturating_add(r as u64))?;
                coord.push(u64::from(start_c).saturating_add(c as u64))?;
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
                src.check_dense_range_limit(&sheet_name)?;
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

        let is_streamable = rb_self.with_source(
            ruby,
            "reader is currently streaming; open a separate Oxcel::Reader for nested reads",
            |src| {
                Ok(matches!(
                    src,
                    WorkbookSource::File(Sheets::Xlsx(_) | Sheets::Xlsb(_))
                        | WorkbookSource::Memory(Sheets::Xlsx(_) | Sheets::Xlsb(_), _)
                ))
            },
        )?;

        if is_streamable {
            let sheet_name = name.clone();
            let resolved_dims = rb_self
                .with_source_without_gvl(ruby, move |src| match src {
                    WorkbookSource::File(Sheets::Xlsx(xlsx)) => {
                        resolve_stream_start_col_xlsx(xlsx, &sheet_name, preserve_leading_empty)
                    }
                    WorkbookSource::Memory(Sheets::Xlsx(xlsx), _) => {
                        resolve_stream_start_col_xlsx(xlsx, &sheet_name, preserve_leading_empty)
                    }
                    WorkbookSource::File(Sheets::Xlsb(xlsb)) => {
                        resolve_stream_start_col_xlsb(xlsb, &sheet_name, preserve_leading_empty)
                    }
                    WorkbookSource::Memory(Sheets::Xlsb(xlsb), _) => {
                        resolve_stream_start_col_xlsb(xlsb, &sheet_name, preserve_leading_empty)
                    }
                    _ => Ok(None),
                })?
                .map_err(|msg| oxcel_err(ruby, msg))?;

            let Some(dims) = resolved_dims else {
                return Ok(ruby.qnil().as_value());
            };

            return rb_self.with_source_mut(ruby, |src| match src {
                WorkbookSource::File(Sheets::Xlsx(xlsx)) => {
                    stream_xlsx_rows(ruby, xlsx, &name, dims, opts, &rb_self.closed)?;
                    Ok(ruby.qnil().as_value())
                }
                WorkbookSource::Memory(Sheets::Xlsx(xlsx), _) => {
                    stream_xlsx_rows(ruby, xlsx, &name, dims, opts, &rb_self.closed)?;
                    Ok(ruby.qnil().as_value())
                }
                WorkbookSource::File(Sheets::Xlsb(xlsb)) => {
                    stream_xlsb_rows(ruby, xlsb, &name, dims, opts, &rb_self.closed)?;
                    Ok(ruby.qnil().as_value())
                }
                WorkbookSource::Memory(Sheets::Xlsb(xlsb), _) => {
                    stream_xlsb_rows(ruby, xlsb, &name, dims, opts, &rb_self.closed)?;
                    Ok(ruby.qnil().as_value())
                }
                _ => Ok(ruby.qnil().as_value()),
            });
        }

        let sheet_name = name.clone();
        let range = rb_self
            .with_source_without_gvl(ruby, move |src| {
                src.check_dense_range_limit(&sheet_name)?;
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

        let leading_cols = if preserve_leading_empty {
            range.start().map(|(_, c)| c as usize).unwrap_or(0)
        } else {
            0
        };
        if leading_cols >= EXCEL_MAX_COL_COUNT {
            return Err(oxcel_err(
                ruby,
                format!(
                    "starting column {leading_cols} exceeds Excel maximum ({EXCEL_MAX_COL_COUNT})"
                ),
            ));
        }

        if preserve_leading_empty && !skip_empty {
            if let Some((start_r, _)) = range.start() {
                if start_r >= EXCEL_MAX_ROW_COUNT {
                    return Err(oxcel_err(
                        ruby,
                        format!(
                            "starting row {start_r} exceeds Excel maximum ({EXCEL_MAX_ROW_COUNT})"
                        ),
                    ));
                }
                for _ in 0..start_r {
                    if rb_self.closed.get() {
                        return Err(closed_err(ruby, "reader already closed"));
                    }
                    let _: Value = ruby.yield_value(ruby.ary_new())?;
                    if rb_self.closed.get() {
                        return Err(closed_err(ruby, "reader already closed"));
                    }
                }
            }
        }

        for row in range.rows() {
            if rb_self.closed.get() {
                return Err(closed_err(ruby, "reader already closed"));
            }
            if skip_empty && row.iter().all(|c| matches!(c, Data::Empty)) {
                continue;
            }
            let total_cols = leading_cols
                .checked_add(row.len())
                .ok_or_else(|| oxcel_err(ruby, "row width exceeds Excel maximum"))?;
            if total_cols > EXCEL_MAX_COL_COUNT {
                return Err(oxcel_err(
                    ruby,
                    format!("row width {total_cols} exceeds Excel maximum ({EXCEL_MAX_COL_COUNT})"),
                ));
            }
            let rb_row = ruby.ary_new_capa(total_cols);
            for _ in 0..leading_cols {
                rb_row.push(ruby.qnil())?;
            }
            for cell in row {
                rb_row.push(data_to_ruby(ruby, cell, coerce_integers)?)?;
            }
            let _: Value = ruby.yield_value(rb_row)?;
            if rb_self.closed.get() {
                return Err(closed_err(ruby, "reader already closed"));
            }
        }
        Ok(ruby.qnil().as_value())
    }
}
