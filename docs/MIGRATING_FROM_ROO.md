# Migrating from `roo` to `oxcel`

`oxcel` replaces `roo`'s pure-Ruby XML parsing with Rust's `calamine` streaming reader (`XlsxCellReader`), delivering **~36x faster reads** and **~6x lower peak RSS (~30 MB flat)** across `.xlsx`, `.xlsm`, `.xlsb`, `.xls`, and `.ods`.

You can migrate in **two safe phases**:

1. **Phase 1 (Drop-in adapter)**: Switch `Roo::Excelx` / `Roo::Spreadsheet` to `Oxcel::Compat::Roo` while keeping your 1-indexed row/cell code intact.
2. **Phase 2 (Idiomatic Oxcel)**: Switch to `Oxcel.each_row` / `Oxcel.each_hash` for zero-overhead O(1) streaming and extensionless upload support (`Tempfile` / `StringIO` / bytes).

---

## Phase 1: Drop-in Adapter (`Oxcel::Compat::Roo`)

Require the opt-in adapter and replace `Roo::Excelx` / `Roo::Spreadsheet`:

```ruby
# Before (roo)
require "roo"

sheet = Roo::Excelx.new(uploaded_file.path).sheet(0)
headers = sheet.row(1)
(2..sheet.last_row).each do |line_number|
  process(sheet.row(line_number), line_number)
end
```

```ruby
# After (Phase 1: Oxcel::Compat::Roo)
require "oxcel/compat/roo"

sheet = Oxcel::Compat::Roo::Excelx.new(uploaded_file.path).sheet(0)
headers = sheet.row(1)
(2..(sheet.last_row || 0)).each do |line_number|
  process(sheet.row(line_number), line_number)
end
```

Supported `Oxcel::Compat::Roo` APIs:
- `Oxcel::Compat::Roo::Excelx.new(path_or_io, extension: nil)`
- `Oxcel::Compat::Roo::Spreadsheet.open(path_or_io, extension: nil)`
- `sheets`, `default_sheet`, `default_sheet=`, `sheet(index_or_name)`, `close`
- 1-indexed `first_row`, `last_row`, `first_column`, `last_column`, `row(n)`, `cell(row, col_or_letter)`
- O(1) streaming `each_row_streaming(offset: 0, max_rows: nil)` (yields `Cell` objects with `.value`, `.coordinate`, `.empty?`)
- `parse(headers: true)` (matches Roo 4.0: includes header row at index 0) and `parse(col_key: "Header", clean: true)` (excludes header row)

---

## Phase 2: Idiomatic `oxcel`

### API Mapping

| `roo` | `oxcel` (Native) | Notes |
|---|---|---|
| `Roo::Excelx.new(path)` | `Oxcel.open(path)` / `Oxcel::Reader.new(path)` | Also accepts `IO`, `StringIO`, `Tempfile`, `Pathname` |
| `Roo::Spreadsheet.open(io, extension: :xlsx)` | `Oxcel.open(io, format: :xlsx)` or `Oxcel.open_bytes(bytes)` | Auto-detects format by magic bytes even without extension |
| `xlsx.sheets` | `reader.sheet_names` | Returns `Array<String>` |
| `sheet.each_row_streaming(offset: 1) { |cells| cells.map(&:value) }` | `Oxcel.each_row(path, coerce_integers: true)` | Yields raw Ruby values directly (no per-cell wrapper objects); supports lazy `.first(N)` |
| `sheet.parse(headers: true).drop(1)` | `Oxcel.each_hash(path, coerce_integers: true)` | Automatically uses first row as header and skips it in yielded hashes |
| `sheet.parse(clean: true)` | `Oxcel.each_hash(path, symbolize_keys: true)` | Stream one hash at a time in O(1) memory |
| `sheet.last_row` / `last_column` | `reader.dimensions(sheet)` | Returns `[rows, cols]` or `nil` |
| `rescue Zip::Error, Roo::Error` | `rescue Oxcel::FileError, Oxcel::Error` | Clean exception hierarchy (`Oxcel::Error < StandardError`) |

### Streaming Example (Replacing `sheet.row(n)` Loops)

Instead of loading the entire sheet into RAM with `sheet.row(2..last_row)`, stream row-by-row with `each_row`:

```ruby
Oxcel.open(uploaded_file.path) do |reader|
  enum = reader.each_row(0, coerce_integers: true)
  header = enum.first
  raise InvalidFileError, "Invalid headers" unless header == REQUIRED_HEADERS

  reader.each_row(0, coerce_integers: true).with_index(1) do |row, line_number|
    next if line_number == 1
    raise InvalidFileError, "Too many rows" if line_number - 1 > MAX_ROW_COUNT

    process(row, line_number)
  end
end
```

---

## Key Gotchas to Watch Out For

1. **0-indexed vs 1-indexed**:
   - Native `Oxcel` (`dimensions`, `merged_regions`, `formulas`) is **0-indexed**; `each_row` yields plain Ruby arrays.
   - `Oxcel::Compat::Roo` preserves Roo's **1-indexed** `row(1)`, `cell(1, 1)` / `cell(1, "A")`, `first_row`, `last_row`.
2. **Integer coercion**:
   - Excel stores all numbers as IEEE 754 `f64`. Pass `coerce_integers: true` to `Oxcel.each_row` / `Oxcel.each_hash` / `Oxcel.read` so whole numbers like `42.0` come back as Ruby `Integer` (`42`), matching Roo's integer behavior. (`Oxcel::Compat::Roo` enables `coerce_integers: true` by default.)
3. **Dates vs Times**:
   - Pure Excel dates (no fractional time component) return Ruby `Date`.
   - Excel datetimes (with fractional time component) return UTC `Time`.
4. **Error handling**:
   - Replace `rescue Zip::Error, Roo::Error` with `rescue Oxcel::FileError, Oxcel::Error` (all Oxcel runtime/format errors inherit from `Oxcel::Error < StandardError`).
5. **Uploaded files without extensions**:
   - Rails `ActionDispatch::Http::UploadedFile` and `Tempfile` often lack a `.xlsx` suffix. `Oxcel` inspects magic bytes automatically (or accepts `format: :xlsx` explicitly), so you never need Roo's `extension: :xlsx` workaround.
6. **Sorbet / Tapioca (`# typed: strict`)**:
   - `oxcel` bundles `rbi/oxcel.rbi`. Run `bin/tapioca gem oxcel` and Sorbet immediately gets strict signatures for `Oxcel`, `Oxcel::Reader`, and `Oxcel::Compat::Roo`.
