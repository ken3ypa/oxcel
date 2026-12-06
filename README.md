# oxcel

[![CI](https://img.shields.io/github/actions/workflow/status/ken3ypa/oxcel/ci.yml?branch=main&label=CI)](https://github.com/ken3ypa/oxcel/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/ken3ypa/oxcel?label=Release)](https://github.com/ken3ypa/oxcel/releases)
[![Ruby](https://img.shields.io/badge/Ruby-%3E%3D%203.2-CC342D)](https://www.ruby-lang.org/)
[![License: MIT](https://img.shields.io/github/license/ken3ypa/oxcel)](LICENSE.txt)

Fast, low-memory Excel reader and writer for Ruby, backed by Rust (calamine and rust_xlsxwriter).

Reads XLSX, XLSM, XLSB, XLS, and ODS files with constant-memory streaming for XLSX, and writes XLSX files in constant memory (~30 MB peak RSS at 100k rows).

Early v0.1 release. The public API may change before 1.0.

## Installation

Add this line to your Gemfile:

```ruby
gem "oxcel"
```

Precompiled native gems are built for macOS, Linux (glibc and musl), and Windows across Ruby 3.2 to 4.0, so no Rust toolchain is required at install time.

## Usage

### Reading spreadsheets

```ruby
# Lazy streaming read (stops parsing after 10 rows)
Oxcel.each_row("orders.xlsx", coerce_integers: true).first(10)

# Stream rows as hashes using the first row as headers
Oxcel.each_hash("orders.xlsx", coerce_integers: true, symbolize_keys: true) do |row|
  puts "#{row[:id]}: #{row[:ordered_on]}"
end

# Read from bytes, IO, StringIO, or extensionless Tempfile
Oxcel.open_bytes(blob.download) do |reader|
  reader.sheets_metadata
  reader.merged_regions
  reader.formulas
end
```

### Declarative exports

Use `Oxcel::Resource` to define reusable, streaming Excel exporters:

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

  column :id,         header: "ID",         width: 10
  column :customer,   header: "Customer",   width: 24 do |order|
    order.customer_name
  end
  column :amount,     header: "Amount",     width: 14, num_format: "#,##0", align: :right
  column :ordered_on, header: "Order Date", width: 14, num_format: "yyyy/mm/dd"
  column :secret,     header: "Internal",   if: ->(params) { params[:admin] }

  after_write do |sheet|
    sheet.add_row(["Total", nil, Oxcel.formula("=SUM(C2:C#{sheet.row_count})")])
  end
end

OrderExporter.new(Order.find_each, params: { admin: true }).save("orders.xlsx")
bytes = OrderExporter.new(Order.find_each).to_bytes

# Combine multiple resources into a single workbook
Oxcel.write("monthly_report.xlsx", constant_memory: true) do |wb|
  OrderExporter.new(Order.find_each).write_to(wb)
  SummaryExporter.new(summaries).write_to(wb)
end
```

### Procedural writing

For custom layouts with merged cells, notes, dropdowns, and sheet protection:

```ruby
Oxcel.write("invoice.xlsx") do |wb|
  header = wb.add_style(bold: true, bg_color: "#1F4E78", font_color: "#FFFFFF", border_bottom: :double)
  money  = wb.add_style(num_format: "#,##0", align: :right)

  wb.add_sheet("Invoice") do |s|
    s.tab_color("#1F4E78")
    s.page_setup(orientation: :landscape, paper_size: :a4, fit_to_pages: [1, 0], header: "&CInvoice", footer: "&R&P / &N")
    s.merge_range(0, 0, 0, 3, "Invoice - Dec 2026", style: header)
    s.add_row(%w[Item Status Amount Link], style: header)
    s.add_row(["Support", "Unpaid", 50_000, Oxcel.link("https://example.com", "Details")], styles: [nil, nil, money, nil])
    s.add_row(["Total", nil, Oxcel.formula("=SUM(C3:C3)"), nil], styles: [nil, nil, money, nil])
    s.add_note(2, 0, "Net 30")
    s.add_dropdown(2, 1, 20, 1, %w[Unpaid Paid Hold])
    s.protect(password: "secret")
  end
end
```

### Rails and configuration

When Rails is loaded, oxcel registers its Railtie automatically and adds an `:xlsx` renderer:

```ruby
class OrdersController < ApplicationController
  def export
    render xlsx: OrderExporter.new(Order.find_each), filename: "orders_2026.xlsx"
  end
end
```

Global defaults can be configured in an initializer:

```ruby
Oxcel.configure do |config|
  config.coerce_integers = true
  config.default_date_format = "yyyy/mm/dd"
  config.default_datetime_format = "yyyy/mm/dd hh:mm:ss"
end
```

## Benchmarks

100,000 rows x 6 columns (mixed Japanese and ASCII text), measured in isolated child processes (OS max RSS) on Ruby 4.0.10 (arm64-darwin25). Reproduce with `ROWS=100000 bundle exec ruby -Ilib bench/benchmark.rb`.

### Write

| Library | Wall time | Peak RSS | Allocations | vs caxlsx |
|---|---:|---:|---:|---|
| Oxcel.write (constant memory) | 0.300s | 30.1 MB | 900k | 15.8x faster, 5.5x less RAM |
| Oxcel::Resource | 0.364s | 30.2 MB | 1.00M | 13.0x faster, 5.5x less RAM |
| caxlsx 4.5 | 4.720s | 166.9 MB | 5.19M | baseline |

### Read

| Library | Wall time | Peak RSS | Allocations | vs roo |
|---|---:|---:|---:|---|
| Oxcel.each_row (XLSX stream) | 0.155s | 30.6 MB | 400k | 35.9x faster, 6.1x less RAM |
| roo 4.0 (each_row_streaming) | 5.568s | 186.5 MB | 19.96M | baseline |

## Migrating from caxlsx or roo

Opt-in compatibility adapters (`oxcel/compat/caxlsx`, `oxcel/compat/roo`) and a streaming workbook diff (`Oxcel.diff`) are included for incremental migration:

- [Migrating from caxlsx](docs/MIGRATING_FROM_CAXLSX.md)
- [Migrating from roo](docs/MIGRATING_FROM_ROO.md)

## Type definitions

Type signatures are bundled in the gem with no runtime dependency on sorbet-runtime:

- Sorbet / Tapioca: [rbi/oxcel.rbi](rbi/oxcel.rbi) (imported via `bin/tapioca gem oxcel`)
- RBS: [sig/oxcel.rbs](sig/oxcel.rbs)

## Development

```bash
bundle install
bundle exec rake test
cargo clippy --manifest-path ext/oxcel/Cargo.toml -- -D warnings
rbs -r date -r time -I sig validate
```

See [CONTRIBUTING.md](CONTRIBUTING.md), [SECURITY.md](SECURITY.md), and [CHANGELOG.md](CHANGELOG.md). An agent skill for coding assistants is also included at [skills/oxcel/SKILL.md](skills/oxcel/SKILL.md).

## License

MIT. See [LICENSE.txt](LICENSE.txt).
