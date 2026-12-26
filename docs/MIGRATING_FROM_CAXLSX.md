# Migrating from `caxlsx` (`axlsx`) to `oxcel`

`oxcel` replaces `caxlsx`'s in-memory DOM writer with Rust's `rust_xlsxwriter` (`constant_memory: true`), keeping peak RSS around ~30 MB and speeding up 100k-row exports by ~15x while releasing Ruby's GVL during serialization.

You can migrate in **two phases**:

1. **Phase 1 (Compatibility adapter + diff verification)**: Switch to `Oxcel::Compat::Caxlsx::Package` and verify value parity against your existing `caxlsx` output with `Oxcel.diff`.
2. **Phase 2 (Native Oxcel)**: Move to `Oxcel.write` or `Oxcel::Exporter` for declarative exporters, batched FFI streaming (`add_rows` / `stream`), formula-injection escaping, and full formatting options.

---

## Phase 1: Compatibility Adapter (`Oxcel::Compat::Caxlsx`)

Require the opt-in adapter and replace `Axlsx::Package` with `Oxcel::Compat::Caxlsx::Package`:

```ruby
# Before (caxlsx)
require "axlsx"

package = Axlsx::Package.new
header_style = package.workbook.styles.add_style(
  b: true,
  bg_color: "1F4E78",
  fg_color: "FFFFFF",
  alignment: { horizontal: :center }
)

package.workbook.add_worksheet(name: "Orders") do |sheet|
  sheet.add_row(["ID", "Customer"], style: header_style, types: %i[string string])
  sheet.add_row([1, "Alice"], types: %i[string string])
end

bytes = package.to_stream.read
```

```ruby
# After (Phase 1: Oxcel::Compat::Caxlsx)
require "oxcel/compat/caxlsx"

package = Oxcel::Compat::Caxlsx::Package.new(escape_formulas: true)
header_style = package.workbook.styles.add_style(
  b: true,
  bg_color: "1F4E78",
  fg_color: "FFFFFF",
  alignment: { horizontal: :center }
)

package.workbook.add_worksheet(name: "Orders") do |sheet|
  sheet.add_row(["ID", "Customer"], style: header_style, types: %i[string string])
  sheet.add_row([1, "Alice"], types: %i[string string])
end

bytes = package.to_stream.read
```

### Verify Value Parity with `Oxcel.diff`

Run both writers in a test or shadow job and compare cell values in O(1) memory:

```ruby
result = Oxcel.diff("legacy_caxlsx.xlsx", "new_oxcel.xlsx", tolerance: 1e-9)
raise result.to_s if result.different?
```

`Oxcel.diff` streams both files in lockstep, ignores trailing `nil` differences by default (`ignore_trailing_nils: true`), and reports exact A1 coordinates (`Orders!C42`) when cell values diverge.

> [!NOTE]
> By default, `Oxcel.diff` compares cell values and sheet names. Pass `check_formulas: true` and `check_merged: true` to also compare formula expressions and merged-cell regions. Visual styles, borders, column widths, notes, and data validations are not compared, so always inspect generated business reports in Excel or LibreOffice before cutting over.

### Compatibility Adapter Limitations

`Oxcel::Compat::Caxlsx` targets tabular exports and common B2B formatting, not the entire `caxlsx` API surface:

- **Supported**: `add_row` (`style:`, `types:`, `height:`), `column_widths`, `merge_cells`, `auto_filter=`, `sheet_view.pane` (frozen panes), `add_comment` (`ref:`, `text:`, `author:`, `width:`, `height:`), `add_data_validation` (`type: :list` with either quoted literals like `'"Open,Closed"'` or sheet range references like `"Lists!$A$1:$A$10"`), and core style options (`b`, `i`, `u`, `strike`, `sz`, `font_name`, `fg_color`, `bg_color`, `format_code`, `alignment`, `border`).
- **Warnings on unsupported options**: Unrecognized style keys and non-`:list` data validations emit a `warn` message rather than failing silently. Watch your test stderr during Phase 1 migration.
- **Compatibility attributes**: `package.use_autowidth = true` applies CJK-aware `autofit(cjk: true)` to sheets without manual `column_widths`. `package.use_shared_strings=` is accepted for source compatibility and ignored (`rust_xlsxwriter` manages string storage internally, and `constant_memory: true` writes inline strings).
- **Not supported in the compatibility adapter**: Charts, embedded images, tables, conditional formatting, and cell-level rich text runs (all of these are supported in native `Oxcel::Sheet`, except pivot tables).

---

## Phase 2: Native `oxcel`

### API Mapping

| `caxlsx` | `oxcel` (Native) | Notes |
|---|---|---|
| `Axlsx::Package.new` + `package.serialize(path)` | `Oxcel.write(path, constant_memory: true) { |workbook| ... }` | ~30 MB flat RSS even at 1M rows; releases GVL on save |
| `package.to_stream.read` | `Oxcel.to_bytes(constant_memory: true) { |workbook| ... }` | Returns binary `String` directly; releases GVL |
| `workbook.add_worksheet(name: "Sales")` | `workbook.add_sheet("Sales")` | Yields `Oxcel::Sheet` |
| `workbook.styles.add_style(b: true, fg_color: "FFFFFF", bg_color: "1F4E78", sz: 12, format_code: "#,##0")` | `workbook.add_style(bold: true, font_color: "#FFFFFF", bg_color: "#1F4E78", font_size: 12, num_format: "#,##0")` | Leading `#` on hex colors |
| `alignment: { horizontal: :right, vertical: :center, wrap_text: true }` | `align: :right, valign: :center, text_wrap: true` | Flat keyword options |
| `border: { style: :thin, color: "000000", edges: [:bottom] }` | `border_bottom: :thin, border_color: "#000000"` | Per-edge or `border:` for all 4 sides |
| `sheet.add_row(values, style: [name_style, amount_style])` | `sheet.add_row(values, styles: [name_style, amount_style])` | `style:` = whole row, `styles:` = per column |
| `sheet.add_row(values, types: %i[string string])` | Pass Ruby `String` values (`value.to_s`) | Preserves leading zeros (e.g. `"00123"`) |
| `sheet.merge_cells("A1:D1")` | `sheet.merge_range(0, 0, 0, 3, "Title", style: header_style)` | **0-indexed** `(first_row, first_col, last_row, last_col)` |
| `sheet.auto_filter = "A1:D10"` | `sheet.autofilter(0, 0, 9, 3)` | **0-indexed** |
| `sheet.sheet_view.pane { |pane| pane.state = :frozen; pane.y_split = 1 }` | `sheet.freeze_panes(1, 0)` | Row/column count to freeze |
| `sheet.add_comment(ref: "A2", text: "Note", author: "QA")` | `sheet.add_note(1, 0, "Note", author: "QA", width: 200, height: 100)` | **0-indexed**; supports author and box dimensions |
| `sheet.add_data_validation("B2:B20", type: :list, formula1: '"Open,Closed"')` | `sheet.add_dropdown(1, 1, 19, 1, %w[Open Closed])` | **0-indexed**; also accepts `Oxcel.formula("=Lists!$A$1:$A$10")` |
| Repeated `sheet.add_row` in a loop | `sheet.stream(relation.find_each) { |record| [...] }` or `Oxcel::Exporter` | Batches 1,024 rows per Rust FFI call |

### Declarative Export with `Oxcel::Exporter`

For ActiveRecord or service-object exports, `Oxcel::Exporter` removes boilerplate while keeping flat memory usage:

```ruby
class StoreCodeExporter
  include Oxcel::Exporter

  sheet_name "Store Codes"
  constant_memory true
  escape_formulas true
  freeze_header true

  column :name, header: "Store Name", width: 28
  column :code, header: "Store Code", width: 28 do |store|
    store.external_system_code.to_s
  end
end

bytes = StoreCodeExporter.new(Store.all).to_bytes
```

---

## Key Gotchas to Watch Out For

1. **0-indexed coordinates**: Native `Oxcel::Sheet` methods (`write_cell`, `merge_range`, `autofilter`, `row_height`, `add_note`, `add_dropdown`) are **0-indexed**. (`Oxcel::Compat::Caxlsx` accepts A1 strings like `"A1:D1"`.)
2. **`constant_memory: true` ordering rules**:
   - Rows are flushed sequentially to a temp buffer as you advance to the next row.
   - Set `row_height(row, height)` **before** writing the next row, and avoid writing back to earlier rows.
   - Features that require random access across the sheet (`merge_range` on already-flushed rows, `add_note` on flushed rows) require `constant_memory: false` (pass `Oxcel::Compat::Caxlsx::Package.new(constant_memory: false)` or `workbook.add_sheet("Report", constant_memory: false)`). `sheet.autofit` and `sheet.autofit(cjk: true)` track widths during writes and work in both modes.
3. **Formula injection protection (`escape_formulas: true`)**:
   - If spreadsheets include untrusted user input, strings beginning with `=`, `+`, `-`, `@`, `\t`, or `\r` can be evaluated as formulas by Excel.
   - Enable `escape_formulas: true` (globally via `Oxcel.configure`, per workbook, or in `Oxcel::Exporter`) to prefix those strings with `'` automatically while still allowing explicit `Oxcel.formula(...)` cells.
4. **Hex colors**: Native `workbook.add_style` expects `"#RRGGBB"` or `"#RGB"`. `Oxcel::Compat::Caxlsx` normalizes `caxlsx`'s `"FFFFFF"` and 8-digit ARGB `"FF1F4E78"` to `"#FFFFFF"` / `"#1F4E78"` automatically.
5. **Per-column types (`types:`) and string preservation**: In `caxlsx`, `types: %i[string integer]` controls whether numeric-looking strings are written as text (`"00123"`) or numbers (`60`). Native `Oxcel::Sheet#add_row`, `#add_rows`, and `#stream` support `types:` (`:auto`, `:string`, `:integer`, `:float`, `:boolean`, as a single symbol or per-column array) in both `constant_memory: true` and `false` modes, while never silently turning non-numeric strings into `0`. To keep Excel from stripping leading zeros when users type into blank template rows, combine `types: :string` with `sheet.column_style(col, num_format: "@")` (supported in both memory modes).
6. **Timezones**: Excel does not store timezone offsets. `oxcel` writes the wall-clock components (`year..sec` plus milliseconds) of the given `Time` object. Convert timestamps to the desired display timezone (e.g. `timestamp.in_time_zone("Asia/Tokyo")`) before writing.
7. **Sorbet / Tapioca (`# typed: strict`)**: `oxcel` ships `rbi/oxcel.rbi` in the gem. Run `bin/tapioca gem oxcel` and Tapioca imports full Sorbet signatures for `Oxcel`, `Oxcel::Exporter`, `Oxcel.diff`, and `Oxcel::Compat::Caxlsx`.
