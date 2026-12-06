# oxcel

[![CI](https://img.shields.io/github/actions/workflow/status/ken3ypa/oxcel/ci.yml?branch=main&label=CI)](https://github.com/ken3ypa/oxcel/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/ken3ypa/oxcel?label=Release)](https://github.com/ken3ypa/oxcel/releases)
[![Ruby](https://img.shields.io/badge/Ruby-%3E%3D%203.3-CC342D)](https://www.ruby-lang.org/)
[![License: MIT](https://img.shields.io/github/license/ken3ypa/oxcel)](LICENSE.txt)

Fast, low-memory Excel reader and writer for Ruby, backed by Rust (`calamine` and `rust_xlsxwriter`).

- Reads `.xlsx`, `.xlsm`, `.xlsb`, `.xls`, and `.ods` with constant-memory streaming for `.xlsx` and `.xlsb`.
- Writes `.xlsx` in constant memory (~30 MB peak RSS at 100k rows).
- Releases Ruby's GVL during file open, workbook serialization, and full-sheet reads so Puma and Sidekiq threads keep running.
- Supports formula-injection escaping (`escape_formulas: true`) and merged-cell value expansion (`expand_merged: true`).

Early `v0.1` release. The public API may change before `1.0`.

## Installation

Precompiled native `.gem` packages are attached to [GitHub Releases](https://github.com/ken3ypa/oxcel/releases) for macOS, Linux (glibc and musl), and Windows across Ruby 3.3 to 4.0, so no Rust toolchain is required when installing a release package:

```bash
gem install oxcel-0.1.0-arm64-darwin.gem
```

To build from source via Bundler (requires a Rust toolchain):

```ruby
gem "oxcel", github: "ken3ypa/oxcel"
```

Once published to RubyGems, `gem "oxcel"` will install the matching precompiled native gem automatically.

## Usage

### Reading spreadsheets

```ruby
# Lazy streaming read (stops parsing after 10 rows and closes the file handle automatically)
preview_rows = Oxcel.each_row("orders.xlsx", coerce_integers: true).first(10)

# Stream rows as hashes using the first row as headers
Oxcel.each_hash("orders.xlsx", coerce_integers: true, symbolize_keys: true) do |row|
  puts "#{row[:id]}: #{row[:ordered_on]}"
end

# Expand merged-cell anchor values across the entire merged region
rows = Oxcel.read("schedule.xlsx", coerce_integers: true, expand_merged: true)

# Read from bytes, IO, StringIO, or extensionless Tempfile
Oxcel.open_bytes(blob.download) do |reader|
  reader.sheets_metadata
  reader.dimensions(0)
  reader.merged_regions(0)
  reader.formulas(0)
end
```

Notes on reading types:

- Pure Excel dates return `Date`. Datetimes return UTC `Time` (Excel stores wall-clock timestamps without a timezone offset).
- Excel formula error cells (`#DIV/0!`, `#N/A`, `#REF!`, etc.) return `Oxcel::CellError` so they remain distinct from plain strings.
- `Reader#dimensions` reads the sheet dimension header in O(1) for `.xlsx` and `.xlsb`, falling back to a sheet scan only when the header is missing or ambiguous, or for `.xls` / `.ods`.

### Declarative exports

Use `Oxcel::Resource` to define reusable, streaming Excel exporters:

```ruby
class OrderExporter
  include Oxcel::Resource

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

OrderExporter.new(Order.find_each, params: { admin: true }).save("orders.xlsx")
bytes = OrderExporter.new(Order.find_each).to_bytes

# Combine multiple resources into a single workbook
Oxcel.write("monthly_report.xlsx", constant_memory: true, escape_formulas: true) do |workbook|
  OrderExporter.new(Order.find_each).write_to(workbook)
  SummaryExporter.new(summaries).write_to(workbook)
end
```

### Procedural writing

For custom layouts with merged cells, notes, dropdowns, and sheet protection:

```ruby
Oxcel.write("invoice.xlsx", escape_formulas: true) do |workbook|
  header_style = workbook.add_style(
    bold: true,
    bg_color: "#1F4E78",
    font_color: "#FFFFFF",
    border_bottom: :double
  )
  money_style = workbook.add_style(num_format: "#,##0", align: :right)

  workbook.add_sheet("Invoice") do |sheet|
    sheet.tab_color("#1F4E78")
    sheet.page_setup(
      orientation: :landscape,
      paper_size: :a4,
      fit_to_pages: [1, 0],
      header: "&CInvoice",
      footer: "&R&P / &N"
    )
    sheet.merge_range(0, 0, 0, 3, "Invoice - Dec 2026", style: header_style)
    sheet.add_row(%w[Item Status Amount Link], style: header_style)
    sheet.add_row(
      ["Support", "Unpaid", 50_000, Oxcel.link("https://example.com", "Details")],
      styles: [nil, nil, money_style, nil]
    )
    sheet.add_row(
      ["Total", nil, Oxcel.formula("=SUM(C3:C3)"), nil],
      styles: [nil, nil, money_style, nil]
    )
    sheet.add_note(2, 0, "Net 30", author: "Billing", width: 200, height: 100)
    sheet.add_dropdown(2, 1, 20, 1, %w[Unpaid Paid Hold])
    sheet.protect(password: "secret")
  end
end
```

`sheet.add_dropdown` also accepts a formula range reference such as `Oxcel.formula("=Lists!$A$1:$A$100")` when the list exceeds Excel's 255-character inline limit.

### Rails and configuration

When Rails is loaded, `oxcel` registers its Railtie automatically, adds the `:xlsx` MIME type, and registers an `:xlsx` ActionController renderer:

```ruby
class OrdersController < ApplicationController
  def index
    orders = Order.order(created_at: :desc)

    respond_to do |format|
      format.html { @orders = orders.limit(50) }
      format.xlsx do
        render xlsx: OrderExporter.new(orders.find_each), filename: "orders_2026.xlsx"
      end
    end
  end
end
```

`render xlsx:` calls `to_bytes` and sends the compressed workbook via `send_data`. For very large exports (hundreds of thousands of rows or multi-megabyte archives), generate the file in a background job with `save(path)` and upload it to object storage instead of buffering the download in a web worker.

Global defaults can be configured in `config/initializers/oxcel.rb`:

```ruby
Oxcel.configure do |config|
  config.coerce_integers = true
  config.escape_formulas = true
  config.default_date_format = "yyyy/mm/dd"
  config.default_datetime_format = "yyyy/mm/dd hh:mm:ss"
end
```

## Benchmarks

100,000 rows x 6 columns (mixed Japanese and ASCII text), measured in isolated child processes (OS max RSS via `getrusage`) on Ruby 4.0 (`arm64-darwin`). Reproduce with `ROWS=100000 bundle exec ruby -Ilib bench/benchmark.rb`.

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

Opt-in compatibility adapters (`oxcel/compat/caxlsx`, `oxcel/compat/roo`) and a streaming value-level workbook diff (`Oxcel.diff`) are included for incremental migration:

- [Migrating from caxlsx](docs/MIGRATING_FROM_CAXLSX.md)
- [Migrating from roo](docs/MIGRATING_FROM_ROO.md)

## Type definitions

Type signatures are bundled in the gem with no runtime dependency on `sorbet-runtime`:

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
