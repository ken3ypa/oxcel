---
name: oxcel
description: Use, configure, and migrate Ruby/Rails apps to oxcel (unified Rust-backed Excel reader and writer using calamine and rust_xlsxwriter). Covers `Oxcel::Exporter` declarative exports, O(1) streaming reads (`each_row` / `each_hash`), formula-injection escaping, merged-cell expansion, report formatting, Rails `render xlsx:`, migrating from caxlsx / roo with `Oxcel::Compat` + `Oxcel.diff`, and Sorbet/Tapioca (`rbi/`) + RBS (`sig/`) type integration.
---

# oxcel

Unified Rust-backed Excel (`.xlsx`, `.xlsm`, `.xlsb`, `.xls`, `.ods`) reader and writer for Ruby 3.3+ and Rails 7/8+. Releases Ruby's GVL during file open, workbook serialization, and full-sheet reads.

## When to Use Which API

| Task | Preferred API | Why |
|---|---|---|
| Export ActiveRecord / domain models to `.xlsx` | `Oxcel::Exporter` | Declarative DSL, pre-compiled extractors, optional `fast_pluck true` zero-AR-instantiation path, batched 1,024-row FFI, `constant_memory: true` (~30 MB flat RSS), `escape_formulas true` |
| Generate upload templates & validate user Excel uploads | `Oxcel::Schema` | Single bidirectional schema for template generation (dropdowns, notes, styles) and O(1) streaming import with A1 error coordinates (`Oxcel::Schema::Issue`) |
| Fill an existing styled `.xlsx` template | `Oxcel::Template` | Rust-backed GVL-free placeholder replacement (`{{key}}`, repeating `{{items.col}}` rows) preserving logos, styles, borders, and auto-shifting merged regions, autofilters, conditional formats, data validations, and `_xlnm.Print_Area` |
| Read password-protected `.xlsx` / `.xlsb` | `password:` option | Native RustCrypto MS-OFFCRYPTO decryption (Agile & Standard) without external tools; in CLI use `--password-env VAR` |
| Custom multi-sheet report (images, charts, tables, conditional formats, rich text) | `Oxcel.write` / `Oxcel.to_bytes` | Full control over `Workbook`, `Style`, `Sheet`, `Oxcel.formula`, `Oxcel.link`, `Oxcel.cell`, `Oxcel.rich_text`, CJK-aware `autofit(cjk: true)` |
| Stream large `.xlsx` / `.xlsb` files without loading into RAM | `Oxcel.each_row` / `Oxcel.each_hash` | True O(1) Rust streaming; lazy `.first(count)` stops early and closes the file handle automatically |
| Read spreadsheets with merged group headers | `expand_merged: true` | Sweep-line O(active) merged-cell expansion in both `read` and streaming `each_row` / `each_hash` |
| Inspect, preview, diff, or convert files from terminal | `oxcel` CLI (`exe/oxcel`) | `oxcel inspect`, `oxcel head`, `oxcel diff --formulas --merged`, `oxcel to-csv --pad-auto --time-format iso8601` |
| Assert spreadsheet outputs and formats in Minitest / RSpec | `require "oxcel/testing"` | `assert_xlsx_equal`, `assert_xlsx_sheet`, `assert_xlsx_rows`, `assert_xlsx_column_format`, `assert_xlsx_cell_format`, and RSpec `have_sheet(...).with_rows(...).with_column_format(...)` |
| Inspect metadata (sheets, dimensions, merged ranges, formulas, number formats) | `Oxcel.open` / `Oxcel.open_bytes` | Works on file paths, `Pathname`, `IO`, `StringIO`, `Tempfile`, raw bytes (magic-byte format detection); O(1) `dimensions` and `column_formats` / `cell_formats` on `.xlsx`/`.xlsb` |
| Rails controller download (buffered or streamed) | `render xlsx:` inside `respond_to` | Railtie auto-registers `:xlsx` MIME type and `ActionController` renderer; pass `stream: true` for 64 KB chunked Rack streaming |
| Incremental migration from `caxlsx`, `roo`, or `rubyXL` | `require "oxcel/compat/caxlsx"` / `roo` | `Oxcel::Compat::Caxlsx::Package`, `Oxcel::Compat::Roo::Excelx`, `Sheet#add_row(..., types:)`, and `Oxcel.diff` parity verification |

## Core Usage Patterns

### 1. Declarative Export (`Oxcel::Exporter`)

```ruby
class OrderExporter
  include Oxcel::Exporter

  sheet_name "Orders"
  constant_memory true
  escape_formulas true
  freeze_header true
  autofilter true
  header_height 24
  header_style(
    bold: true,
    bg_color: "#1F4E78",
    font_color: "#FFFFFF",
    align: :center
  )
  page_setup(
    orientation: :landscape,
    paper_size: :a4,
    fit_to_pages: [1, 0],
    repeat_rows: [0, 0]
  )

  column :id, header: "ID", width: 10
  column :customer, header: "Customer", width: 24 do |order|
    order.customer_name
  end
  column :amount, header: "Amount", width: 14, num_format: "#,##0", align: :right
  column :ordered_on, header: "Order Date", width: 14, num_format: "yyyy/mm/dd"
  column :internal_note, header: "Internal", if: ->(params) { params[:admin] }

  after_write do |sheet|
    total_formula = Oxcel.formula("=SUM(C2:C#{sheet.row_count})")
    sheet.add_row(["Total", nil, total_formula])
  end
end

OrderExporter.new(Order.all, params: { admin: true }).save("orders.xlsx")
bytes = OrderExporter.new(Order.all).to_bytes

# Multi-sheet composition
Oxcel.write("report.xlsx", constant_memory: true, escape_formulas: true) do |workbook|
  OrderExporter.new(Order.all).write_to(workbook)
  SummaryExporter.new(summaries).write_to(workbook)
end
```

### 2. O(1) Streaming Read & Global Configuration

```ruby
# Optional app-wide defaults (e.g. config/initializers/oxcel.rb)
Oxcel.configure do |config|
  config.coerce_integers = true
  config.escape_formulas = true
  config.default_date_format = "yyyy/mm/dd"
end

# Lazy O(1) streaming — stops after 10 rows and closes the file handle automatically
preview_rows = Oxcel.each_row("huge.xlsx", coerce_integers: true).first(10)

# Hash streaming with symbolized keys, merged-cell expansion, and row-limit guard
Oxcel.each_hash("orders.xlsx", coerce_integers: true, symbolize_keys: true, expand_merged: true, max_rows: 100_000) do |row|
  # Values are String, Integer, Float, Date, Time (UTC), Oxcel::TimeOfDay, Oxcel::Duration, Boolean, Oxcel::ErrorValue, or nil
end

# Extensionless Tempfile / UploadedFile / ActiveStorage blob bytes
Oxcel.open_bytes(blob.download) do |reader|
  reader.sheet_names
  reader.sheets_metadata # [{ name:, visibility:, type: }]
  reader.dimensions(0)   # [rows, cols]
  reader.merged_regions(0)
  reader.formulas(0)     # { [row, col] => "SUM(C2:C10)" }
  reader.column_formats(0) # { 1 => "@" }
  reader.cell_formats(0)   # { [1, 0] => "yyyy-mm-dd" }
  reader.to_csv(0, pad_to: :auto, preserve_leading_empty: true, time_format: :iso8601)
  reader.first(5)        # Reader includes Enumerable
end
```

### 3. Procedural Writer and Formatting Features

```ruby
Oxcel.write("invoice.xlsx", constant_memory: false, escape_formulas: true) do |workbook|
  header_style = workbook.add_style(
    bold: true,
    bg_color: "#1F4E78",
    font_color: "#FFFFFF",
    border_bottom: :double
  )
  money_style = workbook.add_style(num_format: "#,##0", align: :right)

  workbook.add_sheet("Invoice") do |sheet|
    sheet.tab_color("#1F4E78")
    sheet.page_setup(orientation: :landscape, paper_size: :a4, fit_to_pages: [1, 0])
    sheet.merge_range(0, 0, 0, 2, "Invoice", style: header_style)
    sheet.add_row(%w[Item Amount Link], style: header_style)
    sheet.add_row(
      ["Support", 50_000, Oxcel.link("https://example.com", "Details")],
      styles: [nil, money_style, nil]
    )
    sheet.add_row(["Total", Oxcel.cell(Oxcel.formula("=SUM(B3:B3)"), style: money_style), nil])
    sheet.add_note(2, 0, "Net 30", author: "Billing", width: 200, height: 100)
    sheet.add_dropdown(2, 0, 20, 0, %w[Support Consulting])
    sheet.freeze_panes(2, 0)
    sheet.protect(password: "secret")
    sheet.autofit
  end
end
```

### 4. Rails Integration

Rails Railtie is auto-registered when Rails is loaded (no manual `require "oxcel/rails"` needed):

```ruby
class OrdersController < ApplicationController
  def index
    orders = Order.order(created_at: :desc)

    respond_to do |format|
      format.html { @orders = orders.limit(50) }
      format.xlsx do
        render xlsx: OrderExporter.new(orders), filename: "orders.xlsx", stream: true
      end
    end
  end
end
```

### 5. Migration Workflow (`caxlsx` / `roo` -> `oxcel`)

1. Start with the lazy-loaded (`autoload`) compatibility adapter for minimal diff first:
   - `Oxcel::Compat::Caxlsx::Package` (or explicit `require "oxcel/compat/caxlsx"`)
   - `Oxcel::Compat::Roo::Excelx` / `Spreadsheet` (or explicit `require "oxcel/compat/roo"`)
2. Verify cell-value, formula, and merged-region parity in tests or shadow runs using O(1) streaming diff (styles and column widths are not compared):
   ```ruby
   result = Oxcel.diff("before.xlsx", "after.xlsx", tolerance: 1e-9, check_formulas: true, check_merged: true)
   raise result.to_s if result.different?
   ```
3. Refactor hot paths to native `Oxcel::Exporter` / `Oxcel.each_row`.

See [docs/MIGRATING_FROM_CAXLSX.md](../../docs/MIGRATING_FROM_CAXLSX.md), [docs/MIGRATING_FROM_ROO.md](../../docs/MIGRATING_FROM_ROO.md), and [docs/MIGRATING_FROM_RUBYXL.md](../../docs/MIGRATING_FROM_RUBYXL.md) for full API tables.

## Type Checking (Sorbet / Tapioca & RBS)

- **Sorbet / Tapioca**: `oxcel` bundles `rbi/oxcel.rbi`. Running `bin/tapioca gem oxcel` imports full strict signatures automatically (including `mixes_in_class_methods` for `Oxcel::Exporter` subclasses, `Oxcel::ErrorValue`, `Oxcel.diff`, and `Oxcel::Compat::*`). No `sorbet-runtime` dependency is added.
- **RBS / Steep / Ruby LSP**: `oxcel` bundles `sig/oxcel.rbs` covering the full public API.

## Common Pitfalls & Rules

1. **`constant_memory: true` limitations**: Rows are flushed sequentially. Do **not** write out-of-order rows or call `merge_range` / `add_note` on already-flushed rows when `constant_memory: true` (`sheet.autofit` and `sheet.autofit(cjk: true)` both track display widths during writes and work with `constant_memory: true`). Use `constant_memory: false` for richly formatted small/medium reports, and `constant_memory: true` for large tabular exports (10k–1M+ rows).
2. **Formula injection**: Enable `escape_formulas: true` whenever exporting user-supplied text to Excel.
3. **0-indexed native coordinates**: All native `Oxcel::Sheet` & `Oxcel::Reader` coordinates (`row`, `col`, `merge_range`, `autofilter`, `formulas`, `merged_regions`) are **0-indexed**. Only `Oxcel::Compat::Roo` uses 1-indexed rows/columns.
4. **Always pass `coerce_integers: true` when reading IDs/counts**: Excel stores numbers as floats; `coerce_integers: true` converts exact whole numbers (`42.0`) to Ruby `Integer` (`42`).
5. **Timezones, pure times, durations & error cells**: Excel has no timezone offset; datetimes read back as UTC `Time`, pure time-of-day cells (`serial < 1.0`) as `Oxcel::TimeOfDay`, elapsed durations (`[h]:mm`) as `Oxcel::Duration`, and formula errors as `Oxcel::ErrorValue` (`#DIV/0!`, `#N/A`, etc.), distinct from `String`.
6. **Hex colors**: Native `add_style` / `tab_color` requires `"#RRGGBB"` or `"#RGB"` (leading `#`).
7. **Cross-workbook styles**: An `Oxcel::Style` belongs to the `Oxcel::Workbook` that created it; reusing it on another workbook raises `ArgumentError`.
8. **Errors**: Rescue `Oxcel::FileError` (corrupt/unreadable/unwritable file), `Oxcel::SheetNotFoundError` (missing sheet or out-of-range index), `Oxcel::RowLimitError` (`max_rows:` exceeded), `Oxcel::ClosedWorkbookError` (mutating after `save`/`to_bytes`), or base `Oxcel::Error < StandardError`.
