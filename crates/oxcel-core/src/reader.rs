use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use calamine::{
    open_workbook_auto, open_workbook_auto_from_rs, open_workbook_from_rs, Data, DataRef,
    Dimensions, Ods, Range, Reader, SheetType, Sheets, Xls, Xlsb, Xlsx,
};

use crate::crypto::{maybe_decrypt, DecryptOutcome, OLE2_MAGIC};

pub const STREAM_INITIAL_CAPA_LIMIT: usize = 256;
pub const EXCEL_MAX_COL_COUNT: usize = 16_384;
pub const EXCEL_MAX_ROW_COUNT: u32 = 1_048_576;
pub const MAX_EXPANDED_MERGE_CELLS: u64 = 10_000_000;
pub const MAX_DENSE_RANGE_CELLS: u64 = 50_000_000;
pub const MAX_ZIP_ENTRIES: usize = 10_000;
pub const MAX_ZIP_ENTRY_UNCOMPRESSED: u64 = 256 * 1024 * 1024;
pub const MAX_ZIP_TOTAL_UNCOMPRESSED: u64 = 512 * 1024 * 1024;
pub const MAX_ZIP_RATIO_THRESHOLD_BYTES: u64 = 10 * 1024 * 1024;
pub const MAX_ZIP_COMPRESSION_RATIO: u64 = 500;
pub const MAX_OLE2_ENCRYPTED_FILE_BYTES: u64 = 528 * 1024 * 1024;

pub fn preflight_zip_check<R: Read + Seek>(reader: &mut R) -> Result<(), String> {
    preflight_zip_check_with_limit(reader, None)
}

pub fn preflight_zip_check_with_limit<R: Read + Seek>(
    reader: &mut R,
    max_entry_uncompressed: Option<u64>,
) -> Result<(), String> {
    let entry_limit = max_entry_uncompressed.unwrap_or(MAX_ZIP_ENTRY_UNCOMPRESSED);
    let total_limit =
        max_entry_uncompressed.map_or(MAX_ZIP_TOTAL_UNCOMPRESSED, |limit| limit.saturating_mul(2));
    let mut magic = [0u8; 4];
    let n = reader.read(&mut magic).unwrap_or(0);
    let _ = reader.seek(SeekFrom::Start(0));
    if n >= 4 && magic == OLE2_MAGIC[..4] {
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
                let mut limited = entry.take(entry_limit.saturating_add(1));
                let mut sink = std::io::sink();
                let actual = std::io::copy(&mut limited, &mut sink)
                    .map_err(|e| format!("Failed to validate ZIP entry compression stream: {e}"))?;
                if actual > entry_limit {
                    return Err(format!(
                        "ZIP entry exceeds safety uncompressed size limit ({actual} bytes > {entry_limit} bytes; pass max_uncompressed_size: to raise the limit)"
                    ));
                }
                actual
            } else {
                uncompressed
            };
            if effective_uncompressed > entry_limit {
                return Err(format!(
                    "ZIP entry exceeds safety uncompressed size limit ({effective_uncompressed} bytes > {entry_limit} bytes; pass max_uncompressed_size: to raise the limit)"
                ));
            }
            if effective_uncompressed > MAX_ZIP_RATIO_THRESHOLD_BYTES {
                if compressed == 0 {
                    return Err("ZIP entry exceeds safety compression ratio limit".to_string());
                }
                if max_entry_uncompressed.is_none()
                    && effective_uncompressed / compressed > MAX_ZIP_COMPRESSION_RATIO
                {
                    return Err(
                        "ZIP entry exceeds safety compression ratio limit (pass max_uncompressed_size: to override)"
                            .to_string(),
                    );
                }
            }
            total_uncompressed = total_uncompressed
                .checked_add(effective_uncompressed)
                .ok_or_else(|| "ZIP archive total uncompressed size overflow".to_string())?;
            if total_uncompressed > total_limit {
                return Err(format!(
                    "ZIP archive exceeds safety total uncompressed size limit ({total_uncompressed} bytes > {total_limit} bytes; pass max_uncompressed_size: to raise the limit)"
                ));
            }
        }
    }
    let _ = reader.seek(SeekFrom::Start(0));
    Ok(())
}

#[derive(Clone)]
pub struct SharedBytes(pub Arc<Vec<u8>>);

impl SharedBytes {
    pub fn as_slice(&self) -> &[u8] {
        &self.0
    }
}

impl AsRef<[u8]> for SharedBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

pub enum WorkbookSource {
    File(Sheets<BufReader<File>>, PathBuf),
    Memory(Sheets<Cursor<SharedBytes>>, SharedBytes, usize),
}

macro_rules! dispatch_sheets {
    ($source:expr, $sheets:ident => $body:expr) => {
        match $source {
            WorkbookSource::File($sheets, _) => $body,
            WorkbookSource::Memory($sheets, _, _) => $body,
        }
    };
}

impl WorkbookSource {
    pub fn mem_bytes(&self) -> usize {
        match self {
            WorkbookSource::File(_, _) => 0,
            WorkbookSource::Memory(_, _, len) => *len,
        }
    }

    pub fn sheet_formats(
        &self,
        name: &str,
        include_cells: bool,
    ) -> Result<crate::formats::SheetFormats, String> {
        match self {
            WorkbookSource::File(Sheets::Xlsx(_), path) => {
                let file = File::open(path).map_err(|e| {
                    format!("Failed to open file {path:?} for format inspection: {e}")
                })?;
                crate::formats::extract_sheet_formats(BufReader::new(file), name, include_cells)
            }
            WorkbookSource::Memory(Sheets::Xlsx(_), shared, _) => {
                crate::formats::extract_sheet_formats(
                    Cursor::new(shared.clone()),
                    name,
                    include_cells,
                )
            }
            _ => {
                if self.sheet_names().iter().any(|n| n == name) {
                    Ok(crate::formats::SheetFormats::default())
                } else {
                    Err(format!("Worksheet {name:?} not found"))
                }
            }
        }
    }

    pub fn sheet_names(&self) -> Vec<String> {
        dispatch_sheets!(self, s => s.sheet_names().to_vec())
    }

    pub fn sheets_metadata(&self) -> &[calamine::Sheet] {
        dispatch_sheets!(self, s => s.sheets_metadata())
    }

    pub fn worksheet_range(&mut self, name: &str) -> Result<Range<Data>, calamine::Error> {
        dispatch_sheets!(self, s => s.worksheet_range(name))
    }

    pub fn worksheet_formula(&mut self, name: &str) -> Result<Range<String>, calamine::Error> {
        dispatch_sheets!(self, s => s.worksheet_formula(name))
    }

    pub fn merged_regions_raw(&mut self, name: &str) -> Result<Vec<Dimensions>, calamine::Error> {
        let mut regions = dispatch_sheets!(self, s => match s {
            Sheets::Xlsx(x) => x.merge_cells_by_sheet_name(name).map_err(calamine::Error::Xlsx)?,
            Sheets::Xlsb(x) => x.merge_cells_by_sheet_name(name).map_err(calamine::Error::Xlsb)?,
            Sheets::Xls(x) => x.merge_cells_by_sheet_name(name).map_err(calamine::Error::Xls)?,
            _ => {
                if s.sheet_names().iter().any(|n| n == name) {
                    Vec::new()
                } else {
                    return Err(calamine::Error::Msg("Worksheet not found"));
                }
            }
        });
        for d in &mut regions {
            normalize_merged_region(d);
        }
        Ok(regions)
    }

    /// Computes `(rows, cols)` in O(1) time/memory for XLSX and XLSB sheets that declare
    /// non-trivial `<dimension>` / `BrtWsDim` headers, falling back safely to full range
    /// inspection only when headers are missing, ambiguous `(0,0)..(0,0)`, or on XLS/ODS.
    pub fn dimensions(&mut self, name: &str) -> Result<(usize, usize), calamine::Error> {
        dispatch_sheets!(self, s => match s {
            Sheets::Xlsx(x) => streamable_dimensions(x, name),
            Sheets::Xlsb(x) => streamable_dimensions(x, name),
            _ => {
                let range = s.worksheet_range(name)?;
                Ok((range.height(), range.width()))
            }
        })
    }

    pub fn check_dense_range_limit(&mut self, name: &str) -> Result<(), String> {
        let dims = dispatch_sheets!(self, s => match s {
            Sheets::Xlsx(x) => x.worksheet_cells_reader(name).ok().map(|r| r.dimensions()),
            Sheets::Xlsb(x) => x.worksheet_cells_reader(name).ok().map(|r| r.dimensions()),
            _ => None,
        });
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

pub fn dims_valid(dims: Dimensions) -> bool {
    dims.end.0 >= dims.start.0
        && dims.end.1 >= dims.start.1
        && (dims.start != (0, 0) || dims.end != (0, 0))
        && dims.end.0 < EXCEL_MAX_ROW_COUNT
        && (dims.end.1 as usize) < EXCEL_MAX_COL_COUNT
}

pub fn is_non_worksheet(metadata: &[calamine::Sheet], name: &str) -> bool {
    metadata
        .iter()
        .find(|s| s.name == name)
        .is_some_and(|s| s.typ != SheetType::WorkSheet)
}

pub type NextCellFn<'a, 'b> =
    &'b mut (dyn FnMut() -> Result<Option<calamine::Cell<DataRef<'a>>>, calamine::Error> + 'b);

pub trait StreamableWorkbook {
    fn with_cells_stream<T, F>(&mut self, name: &str, f: F) -> Result<Option<T>, calamine::Error>
    where
        F: for<'a, 'b> FnOnce(Dimensions, NextCellFn<'a, 'b>) -> T;
    fn merge_cells(&mut self, name: &str) -> Result<Vec<Dimensions>, calamine::Error>;
    fn fallback_range(&mut self, name: &str) -> Result<Range<Data>, calamine::Error>;
}

impl<RS: Read + Seek> StreamableWorkbook for Xlsx<RS> {
    fn with_cells_stream<T, F>(&mut self, name: &str, f: F) -> Result<Option<T>, calamine::Error>
    where
        F: for<'a, 'b> FnOnce(Dimensions, NextCellFn<'a, 'b>) -> T,
    {
        let mut reader = match self.worksheet_cells_reader(name) {
            Ok(reader) => reader,
            Err(calamine::XlsxError::NotAWorksheet(_)) => return Ok(None),
            Err(e) => return Err(calamine::Error::Xlsx(e)),
        };
        let dims = reader.dimensions();
        let mut next = || reader.next_cell().map_err(calamine::Error::Xlsx);
        Ok(Some(f(dims, &mut next)))
    }

    fn merge_cells(&mut self, name: &str) -> Result<Vec<Dimensions>, calamine::Error> {
        self.merge_cells_by_sheet_name(name)
            .map_err(calamine::Error::Xlsx)
    }

    fn fallback_range(&mut self, name: &str) -> Result<Range<Data>, calamine::Error> {
        self.worksheet_range(name).map_err(calamine::Error::Xlsx)
    }
}

impl<RS: Read + Seek> StreamableWorkbook for Xlsb<RS> {
    fn with_cells_stream<T, F>(&mut self, name: &str, f: F) -> Result<Option<T>, calamine::Error>
    where
        F: for<'a, 'b> FnOnce(Dimensions, NextCellFn<'a, 'b>) -> T,
    {
        if is_non_worksheet(self.sheets_metadata(), name) {
            return Ok(None);
        }
        let mut reader = self
            .worksheet_cells_reader(name)
            .map_err(calamine::Error::Xlsb)?;
        let dims = reader.dimensions();
        let mut next = || reader.next_cell().map_err(calamine::Error::Xlsb);
        Ok(Some(f(dims, &mut next)))
    }

    fn merge_cells(&mut self, name: &str) -> Result<Vec<Dimensions>, calamine::Error> {
        self.merge_cells_by_sheet_name(name)
            .map_err(calamine::Error::Xlsb)
    }

    fn fallback_range(&mut self, name: &str) -> Result<Range<Data>, calamine::Error> {
        self.worksheet_range(name).map_err(calamine::Error::Xlsb)
    }
}

pub fn streamable_dimensions<W: StreamableWorkbook>(
    wb: &mut W,
    name: &str,
) -> Result<(usize, usize), calamine::Error> {
    let probe: Option<Result<Option<(usize, usize)>, calamine::Error>> =
        wb.with_cells_stream(name, |dims, next_cell| {
            if dims_valid(dims) {
                let rows = usize::try_from(u64::from(dims.end.0 - dims.start.0) + 1).unwrap_or(0);
                let cols = usize::try_from(u64::from(dims.end.1 - dims.start.1) + 1).unwrap_or(0);
                return Ok(Some((rows, cols)));
            }
            if next_cell()?.is_none() {
                return Ok(Some((0, 0)));
            }
            Ok(None)
        })?;
    match probe {
        None => Ok((0, 0)),
        Some(res) => match res? {
            Some(rc) => Ok(rc),
            None => {
                let range = wb.fallback_range(name)?;
                Ok((range.height(), range.width()))
            }
        },
    }
}

pub fn normalize_merged_region(d: &mut Dimensions) {
    if d.start.0 > d.end.0 {
        std::mem::swap(&mut d.start.0, &mut d.end.0);
    }
    if d.start.1 > d.end.1 {
        std::mem::swap(&mut d.start.1, &mut d.end.1);
    }
}

pub fn normalize_and_dedup_regions(mut regions: Vec<Dimensions>) -> Vec<Dimensions> {
    for d in &mut regions {
        normalize_merged_region(d);
    }
    regions.sort_unstable_by_key(|d| (d.start.0, d.start.1, d.end.0, d.end.1));
    regions.dedup();
    regions
}

pub fn checked_add_merge_budget(total_cells: &mut u64, d: Dimensions) -> Result<(), String> {
    let rows = u64::from(d.end.0 - d.start.0).saturating_add(1);
    let cols = u64::from(d.end.1 - d.start.1).saturating_add(1);
    let region_cells = rows.saturating_mul(cols);
    *total_cells = total_cells.saturating_add(region_cells);
    if region_cells > MAX_EXPANDED_MERGE_CELLS || *total_cells > MAX_EXPANDED_MERGE_CELLS {
        return Err(format!(
            "merged regions exceed safety expansion limit ({MAX_EXPANDED_MERGE_CELLS} cells)"
        ));
    }
    Ok(())
}

pub use crate::error::OpenError;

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

fn magic_format_candidates(magic: &[u8]) -> &'static [&'static str] {
    if magic.starts_with(b"PK\x03\x04") {
        &["xlsx", "xlsb", "ods"]
    } else if magic.starts_with(&OLE2_MAGIC[..4]) {
        &["xls"]
    } else {
        &[]
    }
}

fn try_open_candidates<RS, F>(
    candidates: &[&str],
    mut open_rs: F,
) -> (Option<Sheets<RS>>, Option<String>)
where
    RS: Read + Seek,
    F: FnMut() -> Option<RS>,
{
    let mut first_err: Option<String> = None;
    for &fmt in candidates {
        if let Some(rs) = open_rs() {
            match open_typed_rs_pure(rs, fmt) {
                Ok(sheets) => return (Some(sheets), None),
                Err(OpenError::IoOrFormat(msg)) => {
                    if first_err.is_none() {
                        first_err = Some(msg);
                    }
                }
                Err(OpenError::UnsupportedFormat(_)) => {}
            }
        }
    }
    (None, first_err)
}

fn is_ole2_encrypted_file(path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 8];
    if file.read_exact(&mut magic).is_err() {
        return false;
    }
    if magic != OLE2_MAGIC {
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

pub fn open_path_pure(
    path: &Path,
    format: Option<&str>,
    password: Option<&str>,
) -> Result<WorkbookSource, OpenError> {
    open_path_pure_with_limit(path, format, password, None)
}

pub fn open_path_pure_with_limit(
    path: &Path,
    format: Option<&str>,
    password: Option<&str>,
    max_uncompressed_size: Option<u64>,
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
        return open_bytes_pure_with_limit(raw, format, password, max_uncompressed_size);
    }

    if let Ok(mut check_file) = File::open(path) {
        preflight_zip_check_with_limit(&mut check_file, max_uncompressed_size)
            .map_err(OpenError::IoOrFormat)?;
    }

    if let Some(fmt) = format {
        let file = File::open(path)
            .map_err(|e| OpenError::IoOrFormat(format!("Failed to open file {path:?}: {e}")))?;
        let sheets = open_typed_rs_pure(BufReader::new(file), fmt)?;
        return Ok(WorkbookSource::File(sheets, path.to_path_buf()));
    }

    match open_workbook_auto(path) {
        Ok(sheets) => Ok(WorkbookSource::File(sheets, path.to_path_buf())),
        Err(first_err) => {
            let mut magic = [0u8; 8];
            let candidates = File::open(path)
                .ok()
                .and_then(|mut f| f.read(&mut magic).ok())
                .map(|n| magic_format_candidates(&magic[..n]))
                .unwrap_or(&[]);
            let (opened, fallback_err) =
                try_open_candidates(candidates, || File::open(path).ok().map(BufReader::new));
            if let Some(sheets) = opened {
                return Ok(WorkbookSource::File(sheets, path.to_path_buf()));
            }
            if let Some(fb_err) = fallback_err {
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

pub fn open_bytes_pure(
    data: Vec<u8>,
    format: Option<&str>,
    password: Option<&str>,
) -> Result<WorkbookSource, OpenError> {
    open_bytes_pure_with_limit(data, format, password, None)
}

pub fn open_bytes_pure_with_limit(
    data: Vec<u8>,
    format: Option<&str>,
    password: Option<&str>,
    max_uncompressed_size: Option<u64>,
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
        preflight_zip_check_with_limit(&mut cursor, max_uncompressed_size)
            .map_err(OpenError::IoOrFormat)?;
    }
    let sheets = match format {
        Some(fmt) => open_typed_rs_pure(Cursor::new(shared.clone()), fmt)?,
        None => {
            let candidates = magic_format_candidates(shared.as_slice());
            let (opened, first_err) =
                try_open_candidates(candidates, || Some(Cursor::new(shared.clone())));
            if let Some(s) = opened {
                s
            } else {
                open_workbook_auto_from_rs(Cursor::new(shared.clone())).map_err(|e| {
                    let msg = first_err.unwrap_or_else(|| e.to_string());
                    OpenError::IoOrFormat(format!("Failed to open workbook from bytes: {msg}"))
                })?
            }
        }
    };
    Ok(WorkbookSource::Memory(sheets, shared, mem_len))
}

pub fn expand_range_merged(range: &mut Range<Data>, merged: &[Dimensions]) -> Result<(), String> {
    if merged.is_empty() {
        return Ok(());
    }
    let Some((start_r, start_c)) = range.start() else {
        return Ok(());
    };
    let Some((mut end_r, mut end_c)) = range.end() else {
        return Ok(());
    };

    let unique_merged = normalize_and_dedup_regions(merged.to_vec());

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
        checked_add_merge_budget(&mut total_expanded, *d)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    #[test]
    fn preflight_zip_check_with_limit_respects_custom_ceiling() {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            zw.start_file("xl/worksheets/sheet1.xml", SimpleFileOptions::default())
                .unwrap();
            zw.write_all(&vec![b'a'; 4096]).unwrap();
            zw.finish().unwrap();
        }
        buf.set_position(0);
        let err = preflight_zip_check_with_limit(&mut buf, Some(1024)).unwrap_err();
        assert!(err.contains("max_uncompressed_size:"));

        buf.set_position(0);
        assert!(preflight_zip_check_with_limit(&mut buf, Some(8192)).is_ok());
    }
}
