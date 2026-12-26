# Migrating from `roo` to `oxcel`

`oxcel` replaces `roo`'s pure-Ruby XML parsing with Rust's `calamine` streaming reader (`XlsxCellReader` and `XlsbCellsReader`), delivering **~36x faster reads** and **~6x lower peak RSS (~30 MB flat)** across `.xlsx`, `.xlsm`, `.xlsb`, `.xls`, and `.ods` while releasing Ruby's GVL during file open and full-sheet reads.

You can migrate in **two phases**:

1. **Phase 1 (Compatibility adapter)**: Switch `Roo::Excelx` / `Roo::Spreadsheet` to `Oxcel::Compat::Roo` while keeping your 1-indexed row/cell code intact.
2. **Phase 2 (Native Oxcel)**: Switch to `Oxcel.each_row` / `Oxcel.each_hash` for zero-overhead O(1) streaming, automatic handle cleanup, and extensionless upload support (`Tempfile` / `StringIO` / bytes).

---

## Phase 1: Compatibility Adapter (`Oxcel::Compat::Roo`)

Require the opt-in adapter and replace `Roo::Excelx` or `Roo::Spreadsheet`:

```ruby
# Before (roo)
require "roo"

workbook = Roo::Excelx.new(uploaded_file.path)
sheet = workbook.sheet(0)
headers = sheet.row(1)

(2..sheet.last_row).each do |line_number|
  process_row(sheet.row(line_number), line_number)
end
```

```ruby
# After (Phase 1: Oxcel::Compat::Roo)
require "oxcel/compat/roo"

workbook = Oxcel::Compat::Roo::Excelx.new(uploaded_file.path)
sheet = workbook.sheet(0)
headers = sheet.row(1)

(2..(sheet.last_row || 0)).each do |line_number|
  process_row(sheet.row(line_number), line_number)
end
```

Supported `Oxcel::Compat::Roo` APIs:

- `Oxcel::Compat::Roo::Excelx.new(path_or_io, extension: nil, password: nil, coerce_integers: true, expand_merged: false)`
- `Oxcel::Compat::Roo::Spreadsheet.open(path_or_io, extension: nil, password: nil, coerce_integers: true, expand_merged: false)`
- `sheets`, `default_sheet`, `default_sheet=`, `sheet(index_or_name)`, `close`
- 1-indexed `first_row`, `last_row`, `first_column`, `last_column`, `row(row_number)`, `cell(row_number, col_or_letter)` (safe on empty sheets: returns `nil` / `[]` instead of raising)
- O(1) streaming `each_row_streaming(offset: 0, max_rows: nil, pad_cells: false)` yielding `Cell` objects with `.value`, `.coordinate`, `.empty?`, and `.to_s`
- `parse(headers: true)` (matches Roo 4.0: includes the header row at index 0) and `parse(col_key: "Header", clean: true, allow_missing_headers: false)` (excludes header row)

---

## Phase 2: Native `oxcel`

### API Mapping

| `roo` | `oxcel` (Native) | Notes |
|---|---|---|
| `Roo::Excelx.new(path)` | `Oxcel.open(path)` / `Oxcel::Reader.new(path)` | Also accepts `Pathname`, `IO`, `StringIO`, and `Tempfile` |
| `Roo::Spreadsheet.open(io, extension: :xlsx)` | `Oxcel.open(io, format: :xlsx)` or `Oxcel.open_bytes(bytes)` | Auto-detects format by magic bytes even without an extension |
| `workbook.sheets` | `reader.sheet_names` | Returns `Array<String>` |
| `sheet.each_row_streaming(offset: 1) { |cells| cells.map(&:value) }` | `Oxcel.each_row(path, coerce_integers: true)` | Yields plain Ruby arrays directly; lazy `.first(count)` stops early and closes the file handle |
| `sheet.parse(headers: true).drop(1)` | `Oxcel.each_hash(path, coerce_integers: true)` | Uses the first row as headers and streams one hash at a time in O(1) memory |
| `sheet.parse(clean: true)` | `Oxcel.each_hash(path) { |row| row.transform_values { |val| val.is_a?(String) ? val.strip : val } }` | Strip whitespace explicitly in the block while streaming |
| `sheet.last_row` / `sheet.last_column` | `reader.dimensions(sheet)` | Returns `[rows, cols]`; O(1) header read for `.xlsx` / `.xlsb`, full-sheet fallback for missing headers or `.xls` / `.ods` |
| `rescue Zip::Error, Roo::Error` | `rescue Oxcel::FileError, Oxcel::Error` | Clean exception hierarchy (`Oxcel::Error < StandardError`) |

### Streaming Example (Replacing `sheet.row(line_number)` Loops)

Instead of loading the entire sheet into RAM with `sheet.row(2..last_row)`, stream row-by-row with `each_row`:

```ruby
Oxcel.open(uploaded_file.path) do |reader|
  header = reader.each_row(0, coerce_integers: true).first
  raise InvalidFileError, "Invalid headers" unless header == REQUIRED_HEADERS

  reader.each_row(0, coerce_integers: true).with_index(1) do |row, line_number|
    next if line_number == 1
    raise InvalidFileError, "Too many rows" if line_number - 1 > MAX_ROW_COUNT

    process_row(row, line_number)
  end
end
```

### Expanding Merged Cells

If your spreadsheets use merged cells for grouped rows or multi-column headers, pass `expand_merged: true` to propagate the top-left anchor value across the entire merged region (works with both `read` and streaming `each_row` / `each_hash` on `.xlsx`, `.xlsm`, `.xlsb`, and `.xls`):

```ruby
Oxcel.each_hash("grouped_report.xlsx", coerce_integers: true, expand_merged: true) do |row|
  process_row(row)
end
```

---

## Key Gotchas to Watch Out For

1. **0-indexed vs 1-indexed**:
   - Native `Oxcel` (`dimensions`, `merged_regions`, `formulas`) is **0-indexed**; `each_row` yields plain Ruby arrays.
   - `Oxcel::Compat::Roo` preserves Roo's **1-indexed** `row(1)`, `cell(1, 1)` / `cell(1, "A")`, `first_row`, and `last_row`.
2. **Integer coercion**:
   - Excel stores all numbers as IEEE 754 `f64`. Pass `coerce_integers: true` (or set `Oxcel.config.coerce_integers = true`) so whole numbers like `42.0` return as Ruby `Integer` (`42`), matching Roo's integer behavior. (`Oxcel::Compat::Roo` enables `coerce_integers: true` by default.)
3. **Dates, times, durations, and timezones**:
   - Pure Excel dates (no fractional time component) return Ruby `Date`.
   - Pure Excel time-of-day cells (`serial < 1.0`, e.g. `h:mm`) return `Oxcel::TimeOfDay`, and elapsed duration cells (`[h]:mm`, e.g. `26:30`) return `Oxcel::Duration` (with `#to_i` seconds and `#negative?`).
   - Excel datetimes (and date cells styled with a datetime format such as `yyyy/mm/dd hh:mm`) return UTC `Time` (preserving millisecond precision when present). Because Excel does not store timezone offsets, interpret the wall-clock fields in your application's expected timezone, or call `.to_date` when a date column may carry a datetime format.
4. **Formula error cells (`Oxcel::ErrorValue`)**:
   - Cells containing Excel formula errors (`#DIV/0!`, `#N/A`, `#REF!`, `#NAME?`, `#VALUE!`, `#NUM!`, `#NULL!`) return `Oxcel::ErrorValue` instances (`cell.code` / `cell.to_s` => `"#DIV/0!"`), keeping them distinct from plain text cells containing `"#DIV/0!"`.
5. **Streaming row lengths, rectangular CSV export, and row limits**:
   - `Oxcel.each_row` yields cells up to the last populated cell in each row without padding trailing `nil`s (protecting against sheets whose `<dimension>` tag spans `XFD`). For fixed-width rows, pass `pad_to: n` (and `preserve_leading_empty: true` for offset tables).
   - For rectangular CSV conversion matching Roo's ISO 8601 datetime output, pass `reader.to_csv(sheet, preserve_leading_empty: true, pad_to: :auto, time_format: :iso8601)` (or `format_cell: ->(cell) { ... }`).
   - To enforce an upload row ceiling without manual counters, pass `max_rows: 100_000` to `each_row` or `each_hash` (raises `Oxcel::RowLimitError < Oxcel::Error`).
6. **Uploaded files without extensions**:
   - Rails `ActionDispatch::Http::UploadedFile` and `Tempfile` often lack a `.xlsx` or `.xls` suffix. `Oxcel` inspects magic bytes automatically (or accepts `format: :xlsx` explicitly), so you do not need Roo's `extension: :xlsx` workaround.
7. **Error handling**:
   - Replace `rescue Zip::Error, Roo::Error, IndexError` with `rescue Oxcel::Error` (sheet-lookup errors raise `Oxcel::SheetNotFoundError < Oxcel::Error`, row-limit breaches raise `Oxcel::RowLimitError < Oxcel::Error`, and file/format errors raise `Oxcel::FileError < Oxcel::Error`).
8. **Inspecting number formats in tests**:
   - Use `reader.column_formats(sheet)` / `reader.cell_formats(sheet)` or `Oxcel::Testing` helpers (`assert_xlsx_column_format`, `assert_xlsx_cell_format`, `have_sheet(...).with_column_format(...)`) instead of opening `.xlsx` ZIP/XML internals with `rubyzip` and `Nokogiri`.
9. **Sorbet / Tapioca (`# typed: strict`)**:
   - `oxcel` bundles `rbi/oxcel.rbi`. Run `bin/tapioca gem oxcel` and Sorbet gets strict signatures for `Oxcel`, `Oxcel::Reader`, `Oxcel::ErrorValue`, and `Oxcel::Compat::Roo`.
