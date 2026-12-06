# oxcel

[![CI](https://img.shields.io/github/actions/workflow/status/ken3ypa/oxcel/ci.yml?branch=main&label=CI)](https://github.com/ken3ypa/oxcel/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/ken3ypa/oxcel?label=Release)](https://github.com/ken3ypa/oxcel/releases)
[![Ruby](https://img.shields.io/badge/Ruby-%3E%3D%203.3-CC342D)](https://www.ruby-lang.org/)
[![License: MIT](https://img.shields.io/github/license/ken3ypa/oxcel)](LICENSE.txt)

Fast, low-memory Excel reader, writer, template engine, and importer for Ruby, backed by Rust (`calamine` and `rust_xlsxwriter`).

- **Streaming read**: Reads `.xlsx`, `.xlsm`, `.xlsb`, `.xls`, and `.ods` (including password-protected OOXML Agile/Standard workbooks via `password:`) with constant-memory streaming for `.xlsx` and `.xlsb`, O(1) `dimensions`, and sweep-line merged-cell expansion (`expand_merged: true`).
- **Constant-memory write**: Writes `.xlsx` in flat ~30 MB RSS at 100k rows with images, charts, tables, conditional formats, rich text, CJK-aware `autofit`, and formula-injection escaping (`escape_formulas: true`).
- **Bidirectional schemas (`Oxcel::Schema`)**: Define a schema once to generate formatted `.xlsx` upload templates (with dropdowns and notes) and stream-validate user uploads with A1-coordinate errors.
- **Template fill (`Oxcel::Template`)**: Fill existing `.xlsx` templates (`{{scalar}}`, `{{nested.key}}`, repeating `{{items.col}}` rows) in Rust without losing styles, logos, borders, merged cells, autofilters, conditional formats, data validations, or print areas.
- **Multi-thread safe**: Releases Ruby's GVL during file open, serialization, template rendering, and full-sheet reads so Puma and Sidekiq threads keep running.
- **Built-in CLI & test helpers**: Ships the `oxcel` CLI (`inspect`, `head`, `diff`, `to-csv`) and `oxcel/testing` assertions/matchers for Minitest and RSpec.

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

# Read password-protected workbooks (ECMA-376 Agile & Standard encryption)
# Pass the password from user upload input or credentials/ENV—never hardcode secrets.
Oxcel.open(uploaded_file, password: params[:password]) do |reader|
  rows = reader.read(coerce_integers: true)
end

# Read from bytes, IO, StringIO, or extensionless Tempfile
Oxcel.open_bytes(blob.download) do |reader|
  reader.sheets_metadata
  reader.dimensions(0)
  reader.merged_regions(0)
  reader.formulas(0)
end
```

Notes on reading types:

- Pure Excel dates return `Date`. Datetimes return UTC `Time` with millisecond precision (Excel stores wall-clock timestamps without a timezone offset).
- Excel formula error cells (`#DIV/0!`, `#N/A`, `#REF!`, etc.) return `Oxcel::CellError` so they remain distinct from plain strings.
- `Reader#dimensions` reads the sheet dimension header in O(1) for `.xlsx` and `.xlsb`, falling back to a sheet scan only when the header is missing or ambiguous, or for `.xls` / `.ods`.

### Bidirectional schemas (`Oxcel::Schema`)

Define columns once to generate ready-to-fill upload templates and stream-validate user uploads with A1 error coordinates:

```ruby
class OrderImportSchema
  include Oxcel::Schema

  sheet_name "Orders"
  header_row :auto
  expand_merged true

  column :order_code, header: "Order Code", required: true, format: /\AORD-\d+\z/, width: 18
  column :status, header: "Status", required: true, in: %w[Open Paid Hold], width: 14
  column :amount, header: "Amount", type: :integer, required: true, min: 0, strip_commas: true, normalize_zenkaku: true, num_format: "#,##0", width: 14
  column :ordered_on, header: "Order Date", type: :date, num_format: "yyyy/mm/dd", width: 14
end

# Generate a formatted template with dropdowns and header notes
template_bytes = OrderImportSchema.template_bytes

# Stream-validate an uploaded spreadsheet
result = OrderImportSchema.import(uploaded_file, max_errors: 100)
if result.valid?
  Order.insert_all(result.rows)
else
  result.errors.each { |error| puts "#{error.cell} (#{error.column}): #{error.message}" }
end
```

### Filling existing `.xlsx` templates (`Oxcel::Template`)

Populate styled `.xlsx` templates (preserving logos, borders, print settings, and styles) with automatic repeating-row expansion, per-row relative formula shifting, and range updates for `<mergeCells>`, `<autoFilter>`, `<conditionalFormatting>`, `<dataValidations>`, and `_xlnm.Print_Area`:

```ruby
filled_bytes = Oxcel::Template.render_bytes(
  "templates/invoice.xlsx",
  {
    customer: { name: "Acme Corp" },
    issued_on: Date.new(2026, 12, 6),
    items: [
      { name: "Support Plan", qty: 1, amount: 50_000 },
      { name: "SSL Renewal", qty: 2, amount: 12_000 }
    ],
    total: 62_000
  },
  escape_formulas: true
)
```

Placeholders use `{{key}}` / `{{nested.key}}` for scalars and `{{items.field}}` inside a repeating template row.

### Declarative exports (`Oxcel::Resource`)

Use `Oxcel::Resource` for reusable, streaming Excel exporters. Set `fast_pluck true` when exporting plain ActiveRecord columns to skip model instantiation via `in_batches` + `pluck`:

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

### Procedural writing, visuals, and CJK autofit

For custom reports with merged cells, rich text, tables, charts, conditional formats, images, notes, dropdowns, and CJK-aware `autofit`:

```ruby
Oxcel.write("dashboard.xlsx", constant_memory: false, escape_formulas: true) do |workbook|
  header_style = workbook.add_style(bold: true, bg_color: "#1F4E78", font_color: "#FFFFFF")
  alert_style = workbook.add_style(bg_color: "#FFC7CE", font_color: "#9C0006")
  bold_red = workbook.add_style(bold: true, font_color: "#C00000")
  money_style = workbook.add_style(num_format: "#,##0", align: :right)

  workbook.add_sheet("Summary") do |sheet|
    sheet.tab_color("#1F4E78")
    sheet.add_row(%w[Product Revenue Status Note], style: header_style)
    sheet.add_row(
      ["Coffee Beans", 120_000, "OK", Oxcel.rich_text([["Top: ", bold_red], ["Q4 leader", nil]])],
      styles: [nil, money_style, nil, nil]
    )
    sheet.add_row(["Matcha Latte", -5_000, "NG", "Review pricing"], styles: [nil, money_style, nil, nil])

    sheet.add_table(0, 0, 2, 3, name: "RevenueTable", style: :medium9, banded_rows: true)
    sheet.add_conditional_format(1, 1, 2, 1, type: :cell, criteria: :less_than, value: 0, style: alert_style)
    sheet.add_conditional_format(1, 1, 2, 1, type: :data_bar, bar_color: "#4F81BD")
    sheet.add_chart(
      1, 5,
      type: :column,
      title: "Revenue by Product",
      series: [{ name: "Revenue", categories: "=Summary!$A$2:$A$3", values: "=Summary!$B$2:$B$3" }]
    )
    sheet.add_note(2, 1, "Negative margin", author: "Finance", width: 200, height: 90)
    sheet.add_dropdown(1, 2, 20, 2, %w[OK NG Hold])
    sheet.insert_image(5, 0, "assets/logo.png", scale_width: 0.5, scale_height: 0.5)
    sheet.autofit(cjk: true, min_width: 10, max_width: 45)
  end
end
```

`sheet.autofit(cjk: true)` tracks CJK full-width character widths during writes, so it also works with `constant_memory: true`. `sheet.add_dropdown` also accepts a formula range reference such as `Oxcel.formula("=Lists!$A$1:$A$100")`.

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

`render xlsx:` calls `to_bytes` and sends the compressed workbook via `send_data`. For very large exports, generate the file in a background job with `save(path)` and upload it to object storage instead of buffering the download in a web worker.

Global defaults can be configured in `config/initializers/oxcel.rb`:

```ruby
Oxcel.configure do |config|
  config.coerce_integers = true
  config.escape_formulas = true
  config.default_date_format = "yyyy/mm/dd"
  config.default_datetime_format = "yyyy/mm/dd hh:mm:ss"
end
```

### CLI & testing helpers

Inspect, preview, diff, or convert spreadsheets directly from the terminal:

```bash
oxcel inspect report.xlsx
oxcel head -n 20 --expand-merged report.xlsx
oxcel head --password-env EXCEL_PASSWORD protected.xlsx
oxcel diff --formulas --merged legacy.xlsx migrated.xlsx
oxcel to-csv report.xlsx > report.csv
```

Use `oxcel/testing` in Minitest or RSpec suites:

```ruby
require "oxcel/testing"

# Minitest
include Oxcel::Testing::MinitestAssertions
assert_xlsx_sheet(bytes, "Orders")
assert_xlsx_rows(bytes, [%w[ID Name], [1, "Alice"]], sheet: "Orders")
assert_xlsx_equal(expected_bytes, actual_bytes, check_formulas: true, check_merged: true)

# RSpec
expect(bytes).to have_sheet("Orders").with_rows([%w[ID Name], [1, "Alice"]])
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

Opt-in compatibility adapters (`oxcel/compat/caxlsx`, `oxcel/compat/roo`) and a streaming workbook diff (`Oxcel.diff`, with optional `check_formulas: true` and `check_merged: true`) are included for incremental migration:

- [Migrating from caxlsx](docs/MIGRATING_FROM_CAXLSX.md)
- [Migrating from roo](docs/MIGRATING_FROM_ROO.md)

## Type definitions

Type signatures are bundled in the gem with no runtime dependency on `sorbet-runtime`:

- Sorbet / Tapioca: [rbi/oxcel.rbi](rbi/oxcel.rbi) (imported via `bin/tapioca gem oxcel`)
- RBS: [sig/oxcel.rbs](sig/oxcel.rbs)

## Non-Goals

To keep `oxcel` fast, memory-predictable, and maintainable, the following are intentionally out of scope:

- **In-process Excel formula evaluation**: `oxcel` reads cached formula values and writes/reads formula expressions, leaving recalculation to Excel or LibreOffice.
- **Arbitrary OOXML DOM read-modify-write**: For filling existing formatted reports, use `Oxcel::Template`; full arbitrary mutation of existing workbooks (like `openpyxl` or `excelize`) is not planned.
- **PivotTable generation and encrypted `.xlsx` writing**: `oxcel` focuses on high-throughput tabular exports, structured report generation, template filling, and reading (including decrypting password-protected `.xlsx` / `.xlsb` inputs).

## Development

```bash
bundle install
bundle exec rake test
cargo fmt --all -- --check
cargo clippy --manifest-path ext/oxcel/Cargo.toml -- -D warnings
rbs -r date -r time -I sig validate
```

See [CONTRIBUTING.md](CONTRIBUTING.md), [SECURITY.md](SECURITY.md), and [CHANGELOG.md](CHANGELOG.md). An agent skill for coding assistants is also included at [skills/oxcel/SKILL.md](skills/oxcel/SKILL.md).

## License

MIT. See [LICENSE.txt](LICENSE.txt).
