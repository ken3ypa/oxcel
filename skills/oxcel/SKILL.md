---
name: oxcel
description: Use, configure, and migrate Ruby/Rails apps to `oxcel` (unified Rust-backed Excel reader & writer using `calamine` + `rust_xlsxwriter`). Covers `Oxcel::Resource` declarative exports, O(1) streaming reads (`each_row` / `each_hash`), B2B formatting, Rails `render xlsx:`, migrating from `caxlsx` / `roo` with `Oxcel::Compat` + `Oxcel.diff`, and Sorbet/Tapioca (`rbi/`) + RBS (`sig/`) type integration.
---

# oxcel

Unified Rust-backed Excel (`.xlsx`, `.xlsm`, `.xlsb`, `.xls`, `.ods`) reader and writer for Ruby 3.2+ and Rails 7/8+.

## When to Use Which API

| Task | Preferred API | Why |
|---|---|---|
| Export ActiveRecord / domain models to `.xlsx` | `Oxcel::Resource` | Declarative Alba-style DSL, pre-compiled extractors, batched 1,024-row FFI, `constant_memory: true` (~30 MB flat RSS) |
| Custom multi-sheet / B2B report (merges, notes, dropdowns, page setup) | `Oxcel.write` / `Oxcel.to_bytes` | Full control over `Workbook`, `Style`, `Sheet`, `Oxcel.formula`, `Oxcel.link`, `Oxcel.cell` |
| Stream large `.xlsx` files without loading into RAM | `Oxcel.each_row` / `Oxcel.each_hash` | True O(1) Rust streaming (`XlsxCellReader`); supports lazy `.first(N)` early exit |
| Inspect metadata (sheets, dimensions, merged ranges, formulas) | `Oxcel.open` / `Oxcel.open_bytes` | Works on file paths, `Pathname`, `IO`, `StringIO`, `Tempfile`, raw bytes (magic-byte format detection) |
| Rails controller download | `require "oxcel/rails"` + `render xlsx:` | Registers `:xlsx` MIME type and `ActionController` renderer with RFC 5987 filename support |
| Incremental migration from `caxlsx` | `require "oxcel/compat/caxlsx"` | Drop-in `Oxcel::Compat::Caxlsx::Package` + `Oxcel.diff` parity verification |
| Incremental migration from `roo` | `require "oxcel/compat/roo"` | Drop-in 1-indexed `Oxcel::Compat::Roo::Excelx` / `Spreadsheet.open` |

## Core Usage Patterns

### 1. Declarative Export (`Oxcel::Resource`)

```ruby
class OrderExporter
  include Oxcel::Resource

  sheet_name "Orders"
  constant_memory true
  freeze_header true
  autofilter true
  header_height 24
  header_style bold: true, bg_color: "#1F4E78", font_color: "#FFFFFF", align: :center
  page_setup orientation: :landscape, paper_size: :a4, fit_to_pages: [1, 0], repeat_rows: [0, 0]

  column :id,         header: "ID",     width: 10
  column :customer,   header: "顧客名", width: 24 do |order|
    order.customer_name
  end
  column :amount,     header: "金額",   width: 14, num_format: "#,##0", align: :right
  column :ordered_on, header: "注文日", width: 14, num_format: "yyyy/mm/dd"
  column :internal,   header: "内部",   if: ->(params) { params[:admin] }

  after_write do |sheet|
    sheet.add_row(["合計", nil, Oxcel.formula("=SUM(C2:C#{sheet.row_count})")])
  end
end

# Or shorthand for plain attributes: `columns :id, :name, :email`
OrderExporter.new(Order.find_each, params: { admin: true }).save("orders.xlsx")
bytes = OrderExporter.new(Order.find_each).to_bytes

# Multi-sheet composition:
Oxcel.write("report.xlsx", constant_memory: true) do |wb|
  OrderExporter.new(Order.find_each).write_to(wb)
  SummaryExporter.new(summaries).write_to(wb)
end
```

### 2. O(1) Streaming Read & Global Configuration

```ruby
# Optional app-wide defaults (e.g. config/initializers/oxcel.rb)
Oxcel.configure do |config|
  config.coerce_integers = true
  config.default_date_format = "yyyy/mm/dd"
end

# Lazy O(1) streaming — stops parsing after 10 rows
preview = Oxcel.each_row("huge.xlsx", coerce_integers: true).first(10)

# Hash streaming with symbolized keys
Oxcel.each_hash("orders.xlsx", coerce_integers: true, symbolize_keys: true) do |row|
  # Values are native Ruby String, Integer, Float, Date, Time (UTC), Boolean, or nil
end

# Extensionless Tempfile / UploadedFile / ActiveStorage blob bytes
# Block form auto-closes the underlying file handle via `ensure reader.close`
Oxcel.open_bytes(blob.download) do |reader|
  reader.sheet_names
  reader.sheets_metadata # [{ name:, visibility:, type: }]
  reader.dimensions(0)   # [rows, cols]
  reader.merged_regions(0)
  reader.formulas(0)     # { [row, col] => "SUM(C2:C10)" }
  reader.first(5)        # Reader includes Enumerable
end
```

### 3. Procedural Writer & B2B Features

```ruby
Oxcel.write("invoice.xlsx", constant_memory: false) do |wb|
  hdr   = wb.add_style(bold: true, bg_color: "#1F4E78", font_color: "#FFFFFF", border_bottom: :double)
  money = wb.add_style(num_format: "#,##0", align: :right)

  wb.add_sheet("請求書") do |s|
    s.tab_color("#1F4E78")
    s.page_setup(orientation: :landscape, paper_size: :a4, fit_to_pages: [1, 0])
    s.merge_range(0, 0, 0, 2, "御請求書", style: hdr)
    s.add_row(%w[品目 金額 リンク], style: hdr)
    s.add_row(["保守費用", 50_000, Oxcel.link("https://example.com", "詳細")], styles: [nil, money, nil])
    s.add_row(["合計", Oxcel.cell(Oxcel.formula("=SUM(B3:B3)"), style: money), nil])
    s.add_note(2, 0, "月末締め")
    s.add_dropdown(2, 0, 20, 0, %w[保守費用 開発費用])
    s.freeze_panes(2, 0)
    s.protect(password: "secret")
    s.autofit
  end
end
```

### 4. Rails Integration

Rails Railtie is auto-registered when Rails is loaded (no manual `require "oxcel/rails"` needed):

```ruby
class OrdersController < ApplicationController
  def export
    render xlsx: OrderExporter.new(Order.find_each), filename: "orders.xlsx"
  end
end
```

### 5. Migration Workflow (`caxlsx` / `roo` -> `oxcel`)

1. Start with the lazy-loaded (`autoload`) compatibility adapter for minimal diff first:
   - `Oxcel::Compat::Caxlsx::Package` (or explicit `require "oxcel/compat/caxlsx"`)
   - `Oxcel::Compat::Roo::Excelx` / `Spreadsheet` (or explicit `require "oxcel/compat/roo"`)
2. Verify output parity in tests or shadow runs using O(1) streaming diff:
   ```ruby
   diff = Oxcel.diff("before.xlsx", "after.xlsx", tolerance: 1e-9)
   raise diff.to_s if diff.different?
   ```
3. Refactor hot paths to native `Oxcel::Resource` / `Oxcel.each_row`.

See [docs/MIGRATING_FROM_CAXLSX.md](../../docs/MIGRATING_FROM_CAXLSX.md) and [docs/MIGRATING_FROM_ROO.md](../../docs/MIGRATING_FROM_ROO.md) for full API tables.

## Type Checking (Sorbet / Tapioca & RBS)

- **Sorbet / Tapioca**: `oxcel` bundles `rbi/oxcel.rbi`. Running `bin/tapioca gem oxcel` imports full strict signatures automatically (including `mixes_in_class_methods` for `Oxcel::Resource` subclasses, `Oxcel.diff`, and `Oxcel::Compat::*`). No `sorbet-runtime` dependency is added.
- **RBS / Steep / Ruby LSP**: `oxcel` bundles `sig/oxcel.rbs` covering the full public API.

## Common Pitfalls & Rules

1. **`constant_memory: true` limitations**: Rows are flushed sequentially. Do **not** call `autofit`, write out-of-order rows, or call `merge_range` / `add_note` on already-flushed rows when `constant_memory: true`. Use `constant_memory: false` for richly formatted small/medium reports, and `constant_memory: true` for large tabular exports (10k–1M+ rows).
2. **0-indexed native coordinates**: All native `Oxcel::Sheet` & `Oxcel::Reader` coordinates (`row`, `col`, `merge_range`, `autofilter`, `formulas`, `merged_regions`) are **0-indexed**. Only `Oxcel::Compat::Roo` uses 1-indexed rows/columns.
3. **Always pass `coerce_integers: true` when reading IDs/counts**: Excel stores numbers as floats; `coerce_integers: true` converts exact whole numbers (`42.0`) to Ruby `Integer` (`42`).
4. **Hex colors**: Native `add_style` / `tab_color` requires `"#RRGGBB"` or `"#RGB"` (leading `#`).
5. **Cross-workbook styles**: An `Oxcel::Style` belongs to the `Oxcel::Workbook` that created it; reusing it on another workbook raises `ArgumentError`.
6. **Errors**: Rescue `Oxcel::FileError` (corrupt/unreadable/unwritable file), `Oxcel::ClosedWorkbookError` (mutating after `save`/`to_bytes`), or base `Oxcel::Error < StandardError`.
