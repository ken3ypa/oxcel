# oxcel

Blazing-fast, constant-memory Excel (`.xlsx`, `.xlsm`, `.xlsb`, `.xls`, `.ods`) reader & writer for Ruby powered by Rust (`calamine` + `rust_xlsxwriter`).

> **Status:** Early `v0.1` release. The public API may evolve before `1.0`.

## Benchmarks (100,000 rows × 6 cols, Ruby 4.0.10, Apple Silicon)

| Operation | `Oxcel` | Legacy Incumbent | Speedup | Ruby Allocations |
|---|---:|---:|---:|---:|
| **Write** (100k rows) | **0.307s** | `Caxlsx`: 4.650s | **15.2x faster** | **5.7x fewer** (900k vs 5.13M) |
| **Read** (100k rows) | **0.159s** | `Roo::Excelx`: 5.788s | **36.4x faster** | **49.8x fewer** (400k vs 19.9M) |

## Features

- **Unified Read + Write** in a single precompiled Rust gem (no C compiler or Rust toolchain needed for end users)
- **Constant-memory XLSX writing** (`constant_memory: true`) for 100k–1M row exports without Sidekiq/Solid Queue OOMs
- **Streaming row/hash reading** from file paths, `IO`/`StringIO`, or raw bytes (`Oxcel.open_bytes` for ActiveStorage/uploads)
- **Native Ruby types**: `Integer`, `Float`, `BigDecimal`, `Date`, `Time`, `Boolean`, `Oxcel.formula`, `Oxcel.link`, `Oxcel.cell`
- **Rich styling**: reusable Rust-cached styles, per-column `styles:`, `merge_range`, `autofilter`, `freeze_panes`, `column_widths`, `row_height`, `autofit`
- **Rails Railtie**: `require "oxcel/rails"` registers the `:xlsx` MIME type and `render xlsx:` controller renderer

## Usage

```ruby
require "oxcel"

# Write with constant memory, styles, native dates, formulas & hyperlinks
Oxcel.write("sales.xlsx", constant_memory: true) do |wb|
  header = wb.add_style(bold: true, bg_color: "#1F4E78", font_color: "#FFFFFF", align: :center)
  money = wb.add_style(num_format: "#,##0", align: :right)
  jp_date = wb.add_style(num_format: "yyyy/mm/dd")

  wb.add_sheet("売上") do |s|
    s.freeze_panes(1, 0)
    s.column_widths(10, 24, 14, 14)
    s.add_row(%w[ID 商品名 金額 販売日], style: header)
    s.stream(Order.find_each, styles: [nil, nil, money, jp_date]) do |o|
      [o.id, o.product_name, o.amount, o.ordered_on]
    end
  end
end

# Stream read directly from file, IO, or ActiveStorage bytes
Oxcel.each_hash("sales.xlsx", coerce_integers: true, symbolize_keys: true) do |row|
  puts row
end
```

## Development

```bash
bundle install
bundle exec rake test
ROWS=100000 bundle exec ruby -Ilib bench/benchmark.rb
```
