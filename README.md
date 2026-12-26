<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/logo-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/logo-light.svg" />
  <img src="docs/assets/logo-light.svg" alt="oxcel" width="248" />
</picture>

<p>Fast, constant-memory Excel (XLSX, XLS, XLSB, ODS) reader, writer, validator, and template engine for Ruby, backed by Rust.</p>

[![CI](https://img.shields.io/github/actions/workflow/status/ken3ypa/oxcel/ci.yml?branch=main&label=CI)](https://github.com/ken3ypa/oxcel/actions/workflows/ci.yml)
[![Gem Version](https://img.shields.io/gem/v/oxcel)](https://rubygems.org/gems/oxcel)
[![Release](https://img.shields.io/github/v/release/ken3ypa/oxcel?label=Release)](https://github.com/ken3ypa/oxcel/releases)
[![Ruby](https://img.shields.io/badge/Ruby-%3E%3D%203.3-CC342D)](https://www.ruby-lang.org/)
[![License: MIT](https://img.shields.io/github/license/ken3ypa/oxcel)](LICENSE.txt)

<p>
  <a href="#why-oxcel">Why oxcel</a> ·
  <a href="#comparison-with-ruby-excel-gems">Comparison</a> ·
  <a href="#capabilities">Capabilities</a> ·
  <a href="#installation">Installation</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#exporting-spreadsheets">Exporters</a> ·
  <a href="#validating-uploads-and-generating-templates">Schemas</a> ·
  <a href="#filling-existing-xlsx-templates">Templates</a> ·
  <a href="#reading-spreadsheets-and-encrypted-workbooks">Reading</a> ·
  <a href="#rails-integration-and-configuration">Rails</a> ·
  <a href="#benchmarks">Benchmarks</a> ·
  <a href="CHANGELOG.md">Changelog</a>
</p>

</div>

## Why oxcel

Ruby applications often stack three or four spreadsheet gems (`caxlsx` or `fast_excel` to write, `roo` or `creek` to read, `rubyXL` to fill templates, and Python's `msoffcrypto-tool` to decrypt password-protected uploads). `oxcel` replaces that stack with one native gem powered by Rust (`calamine`, `rust_xlsxwriter`, RustCrypto, and `oxcel-core`):

- Fast read and write paths in constant memory: on 100,000 rows x 6 columns, `Oxcel.write(constant_memory: true)` runs in ~0.34s at ~29 MB peak RSS, and `Oxcel.each_row` streams in ~0.15s at ~29 MB peak RSS.
- No GVL stalls in Puma or Sidekiq: file I/O, AES decryption, XML serialization, and template rendering release Ruby's GVL via `rb_thread_call_without_gvl2`.
- Built for Japanese and business spreadsheets: supports `<rPh>` furigana-safe template filling, full-width (`zenkaku`) schema normalization, CJK-aware `autofit(cjk: true)`, `escape_formulas: true`, and pure-Rust MS-OFFCRYPTO decryption.
- Zero-compile installation: precompiled native gems ship for 7 platforms across Ruby 3.3, 3.4, and 4.0, with automatic Rails `render xlsx:` integration and opt-in `caxlsx`/`roo` compatibility adapters.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/benchmarks-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/benchmarks-light.svg" />
    <img src="docs/assets/benchmarks-light.svg" alt="oxcel 100,000-row wall time and peak RSS benchmark against fast_excel, write_xlsx, caxlsx, rubyXL, simple_xlsx_reader, creek, and roo" width="100%" />
  </picture>
</p>

> [!NOTE]
> `oxcel` is at `v0.7`. The public API may evolve before `1.0`.

## Comparison with Ruby Excel gems

| Gem | Engine | Read formats | Constant-memory write | Template fill | Decrypt (`password:`) | Upload schema |
|---|---|---|---|---|---|---|
| `oxcel` | Rust native (GVL-free) | `.xlsx`, `.xlsm`, `.xlsb`, `.xls`, `.ods` | Yes (~29 MB / 100k rows) | Yes (`Oxcel::Template`) | Yes (Agile & Standard) | Yes (`Oxcel::Schema`) |
| `fast_excel` | C (`libxlsxwriter` via FFI) | No | Yes (~32 MB / 100k rows) | No | No | No |
| `xlsxtream` | Pure Ruby | No | Yes (~31 MB / 100k rows, unstyled) | No | No | No |
| `caxlsx` | Pure Ruby | No | No (~162 MB / 100k rows) | No | No | No |
| `write_xlsx` | Pure Ruby | No | No (~253 MB / 100k rows) | No | No | No |
| `simple_xlsx_reader` | Ruby + Nokogiri | `.xlsx` | No | No | No | No |
| `creek` | Ruby + Nokogiri | `.xlsx`, `.xlsm` | No | No | No | No |
| `roo` | Ruby + Nokogiri | `.xlsx`, `.xlsm`, `.ods`, `.csv` | No | No | No | No |
| `rubyXL` | Pure Ruby | `.xlsx`, `.xlsm` | No (~1.6 GB / 100k rows) | DOM edit | No | No |

## Capabilities

| Task | API | Details |
|---|---|---|
| Export large datasets | `Oxcel::Exporter` | Declarative DSL, `constant_memory: true` (~29 MB RSS at 100k rows), ActiveRecord `fast_pluck true`, `escape_formulas: true`, Rails `render xlsx:` |
| Upload templates and validation | `Oxcel::Schema` | Generates formatted `.xlsx` templates (dropdowns with automatic hidden-sheet spill past 255 bytes, header notes) and stream-validates uploads with A1 error coordinates (`C14`) |
| Fill designer `.xlsx` templates | `Oxcel::Template` | Replaces `{{key}}` / `{{nested.key}}` and expands repeating `{{items.col}}` rows while shifting per-row formulas, `mergeCells`, `autoFilter`, `conditionalFormatting`, `dataValidations`, and `_xlnm.Print_Area` |
| Stream-read spreadsheets | `Oxcel.each_row`, `each_hash`, `open` | Reads `.xlsx`, `.xlsm`, `.xlsb`, `.xls`, and `.ods` with row-streaming for `.xlsx`/`.xlsb` (O(1) per row + shared string table size), O(1) `dimensions`, and sweep-line `expand_merged: true` |
| Decrypt password-protected files | `password:` option | Pure-Rust MS-OFFCRYPTO decryption (ECMA-376 Agile AES-128/192/256-CBC with SHA-1/256/384/512 and Standard AES-ECB with SHA-1), GVL-free |
| Build styled reports | `Oxcel.write`, `Oxcel.to_bytes` | Images, native Excel tables, charts, conditional formats, rich text, dropdowns, notes, page setup, and CJK-aware `autofit(cjk: true)` |
| Inspect, diff, and test | `oxcel` CLI, `Oxcel.diff`, `oxcel/testing` | Terminal `inspect` / `head` / `diff` / `to-csv` (`--password-env`), structural diff (`check_formulas:`, `check_merged:`), Minitest assertions, and RSpec matchers |
| Incremental migration | `Oxcel::Compat::Caxlsx`, `Oxcel::Compat::Roo` | Lazy-loaded compatibility adapters backed by the Rust reader and writer |

## Installation

Add `oxcel` to your Gemfile:

```ruby
gem "oxcel"
```

Or install it directly:

```bash
gem install oxcel
```

Precompiled native `.gem` packages are published to RubyGems and attached to [GitHub Releases](https://github.com/ken3ypa/oxcel/releases) for 7 platforms (`arm64-darwin`, `x86_64-darwin`, `x86_64-linux`, `aarch64-linux`, `x86_64-linux-musl`, `aarch64-linux-musl`, and `x64-mingw-ucrt`) across Ruby 3.3, 3.4, and 4.0. Bundler and RubyGems pick the matching platform gem automatically, so no Rust toolchain is required on application servers or in Docker images.

To install a specific precompiled package downloaded from GitHub Releases:

```bash
gem install oxcel-0.7.0-arm64-darwin.gem
```

To build from source via Bundler (requires Rust 1.89+):

```ruby
gem "oxcel", github: "ken3ypa/oxcel"
```

## Quick start

Write a workbook in constant memory and stream it back as Ruby hashes:

```ruby
require "oxcel"

Oxcel.write("sales.xlsx", constant_memory: true) do |workbook|
  header = workbook.add_style(bold: true)

  workbook.add_sheet("Orders") do |sheet|
    sheet.add_row(%w[id customer amount ordered_on], style: header)
    sheet.add_row([1, "Acme Corp", 12_500, Date.new(2026, 12, 12)])
    sheet.add_row([2, "Globex", 8_400, Date.new(2026, 12, 13)])
  end
end

Oxcel.each_hash("sales.xlsx", coerce_integers: true, symbolize_keys: true) do |row|
  puts "#{row[:id]} #{row[:customer]}: #{row[:amount]} (#{row[:ordered_on]})"
end
```

## Exporting spreadsheets

Use `Oxcel::Exporter` for declarative, streaming exports. Setting `fast_pluck true` streams plain ActiveRecord columns via `in_batches` and `pluck` without instantiating model objects:

```ruby
class OrderExporter
  include Oxcel::Exporter

  sheet_name "Orders"
  constant_memory true
  escape_formulas true
  fast_pluck true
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
  column :customer_name, header: "Customer", width: 24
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
```

Custom column blocks (`column(:customer) { |order| order.customer.name }`) fall back automatically to batched streaming via `find_each`, unless the relation uses a custom `order`, `limit`, `offset`, `group`, or has no primary key. Multiple exporters can write to separate sheets in one workbook with `write_to`:

```ruby
Oxcel.write("monthly_report.xlsx", constant_memory: true, escape_formulas: true) do |workbook|
  OrderExporter.new(Order.all).write_to(workbook)
  SummaryExporter.new(summaries).write_to(workbook)
end
```

## Validating uploads and generating templates

`Oxcel::Schema` defines an import contract in one class. It generates formatted `.xlsx` upload templates (styled headers, notes, widths, number formats, and dropdowns that spill to a hidden sheet past Excel's 255-byte limit) and stream-validates uploads with A1 error coordinates.

Header matching runs in two passes: exact normalized headers first (so pairs like `"金額（税抜）"` and `"金額（税込）"` stay distinct), then parenthetical-stripped matching for headers like `"注文番号（必須）"`.

```ruby
class OrderImportSchema
  include Oxcel::Schema

  sheet_name "Orders"
  header_row :auto
  expand_merged true

  column :order_code, header: "Order Code", aliases: ["注文番号"], required: true, unique: true, pattern: /\AORD-\d+\z/, width: 18
  column :status, header: "Status", required: true, in: %w[Open Paid Hold], width: 14
  column :amount, header: "Amount", type: :integer, required: true, min: 0, strip_commas: true, strip_currency: true, normalize_zenkaku: true, num_format: "#,##0", width: 14
  column :ordered_on, header: "Order Date", type: :date, num_format: "yyyy/mm/dd", width: 14
end

template_bytes = OrderImportSchema.template_bytes

result = OrderImportSchema.import(
  uploaded_file,
  password: params[:password],
  max_errors: 100,
  locale: :ja # built-in :en and :ja catalogs; also exposes issue.code and issue.params
)

if result.valid?
  Order.insert_all(result.rows)
else
  result.errors.each do |error|
    puts "#{error.cell_ref} [#{error.code}] (#{error.column}): #{error.message}"
  end

  # Return a red-highlighted workbook with cell notes and an `_Errors` sheet with =HYPERLINK(...) jumps
  error_xlsx_bytes = result.error_workbook(locale: :ja)
end
```

`unique: true` (or `unique: :case_insensitive`) also works in streaming mode with `each_valid_row` / `each_valid_row_bytes`, and `strict: true` enables strict sheet matching (`strict_sheet: true`) and duplicate header detection (`duplicate_headers: :raise`):

```ruby
OrderImportSchema.each_valid_row(
  uploaded_file,
  on_error: ->(errors, line) { Rails.logger.warn("Row #{line}: #{errors.map(&:message).join(', ')}") }
) do |row, _line|
  Order.create!(row)
end
```

## Filling existing xlsx templates

`Oxcel::Template` fills designer-made `.xlsx` workbooks in Rust without holding the GVL, keeping logos, borders, column widths, number formats, and print settings intact.

Placeholders use `{{key}}` and `{{nested.key}}` for scalar values and `{{items.field}}` inside a repeating template row. When repeating rows expand or collapse, `oxcel` updates relative row formulas while preserving `$` absolute and external workbook references, strips stale cached `<v>` values and `calcChain.xml` so Excel recalculates on open, ignores Japanese `<rPh>` furigana runs, and shifts `<mergeCells>`, `<autoFilter>`, `<conditionalFormatting>`, `<dataValidations>`, `<dimension>`, and `_xlnm.Print_Area`.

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

To write directly to disk, use `Oxcel::Template.render("templates/invoice.xlsx", data, to: "invoice_filled.xlsx", escape_formulas: true)`.

## Reading spreadsheets and encrypted workbooks

```ruby
# Lazy row-streaming read (stops after 10 rows and closes the file handle)
preview_rows = Oxcel.each_row("orders.xlsx", coerce_integers: true).first(10)

# Stream rows as hashes using the first row as headers
Oxcel.each_hash("orders.xlsx", coerce_integers: true, symbolize_keys: true) do |row|
  puts "#{row[:id]}: #{row[:ordered_on]}"
end

# Expand merged-cell anchor values across each merged region
rows = Oxcel.read("schedule.xlsx", coerce_integers: true, expand_merged: true)

# Decrypt password-protected OOXML workbooks (Agile and Standard encryption)
# Pass the password from user upload input, Rails credentials, or ENV.
Oxcel.open(uploaded_file, password: params[:password]) do |reader|
  reader.sheets_metadata
  reader.dimensions(0)
  reader.merged_regions(0)
  reader.formulas(0)
  rows = reader.read(0, coerce_integers: true)
end
```

Reader behavior notes:

- Pure Excel dates return `Date`. Datetimes return UTC `Time` because Excel stores wall-clock timestamps without a timezone offset. Pure time cells return `Oxcel::TimeOfDay`, and elapsed durations (`[h]:mm`) return `Oxcel::Duration`.
- Excel formula error cells (`#DIV/0!`, `#N/A`, `#REF!`, etc.) return `Oxcel::ErrorValue` so they remain distinct from strings.
- `Reader#dimensions` reads the sheet header in O(1) for `.xlsx` and `.xlsb`, falling back to a range scan when the header is missing or ambiguous, or for `.xls` and `.ods`.
- Opening a password-protected workbook without `password:` raises `Oxcel::FileError`. Passing `password:` on an unencrypted file opens it normally.

## Custom reports, visuals, and CJK autofit

Use `Oxcel.write` or `Oxcel.to_bytes` directly for multi-sheet dashboards and formatted reports:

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
    sheet.add_image(5, 0, "assets/logo.png", scale_width: 0.5, scale_height: 0.5)
    sheet.autofit(cjk: true, min_width: 10, max_width: 45)
  end
end
```

`sheet.autofit(cjk: true)` tracks full-width CJK, numeric, date, and hyperlink display widths during writes, so it works with `constant_memory: true` as well. `sheet.add_dropdown` accepts either an inline array of strings or a range formula (`Oxcel.formula("=Lists!$A$1:$A$100")`).

## Rails integration and configuration

When Rails is loaded, `oxcel` registers its Railtie automatically, adds the `:xlsx` MIME type, and registers an `:xlsx` ActionController renderer:

```ruby
class OrdersController < ApplicationController
  def index
    orders = Order.order(created_at: :desc)

    respond_to do |format|
      format.html { @orders = orders.limit(50) }
      format.xlsx do
        render xlsx: OrderExporter.new(orders), filename: "orders_2026.xlsx"
      end
    end
  end
end
```

`render xlsx:` buffers the compressed workbook via `to_bytes` and sends it with `send_data` by default. Pass `stream: true` to write to a temporary file and stream it in 64 KB chunks via a Rack body (automatically unlinking the temp file on close) so large exports stay flat in memory:

```ruby
render xlsx: OrderExporter.new(orders), filename: "orders_2026.xlsx", stream: true
```

For multi-minute exports, write the file in a background job with `save(path)` and upload it to object storage.

Global defaults can be configured in `config/initializers/oxcel.rb`:

```ruby
Oxcel.configure do |config|
  config.coerce_integers = true
  config.constant_memory = true
  config.escape_formulas = true
  config.large_integers = :raise      # :float (default), :string, or :raise (Oxcel::DataLossError on |n| > 2^53)
  config.on_truncate = :raise         # :truncate (default), :warn, or :raise (Oxcel::DataLossError on > 32,767 UTF-16 units)
  config.duplicate_headers = :raise   # :last (default) or :raise (Oxcel::DuplicateHeaderError)
  config.strict_sheet = true          # raise when Schema sheet_name is missing
  config.locale = :en                 # :en (default) or :ja (or custom registered via Oxcel::Schema::Messages.register)
  config.default_date_format = "yyyy/mm/dd"
  config.default_datetime_format = "yyyy/mm/dd hh:mm:ss"
end
```

You can also pass `strict: true` per call on `Oxcel.write`, `Oxcel.to_bytes`, `Oxcel::Template.render`, `Oxcel::Exporter`, `Oxcel.each_hash`, and `Oxcel::Schema.import` to turn on zero-silent-data-loss checks (`large_integers: :raise`, `on_truncate: :raise`, `duplicate_headers: :raise`, `strict_sheet: true`).

## CLI and test helpers

Inspect, preview, diff, or convert spreadsheets from the terminal. For password-protected files, pass the password via an environment variable (`--password-env`) so it stays out of shell history:

```bash
oxcel inspect report.xlsx
oxcel head -n 20 --expand-merged report.xlsx
oxcel head --password-env EXCEL_PASSWORD protected.xlsx
oxcel diff --formulas --merged legacy.xlsx migrated.xlsx
oxcel to-csv --pad-auto --time-format iso8601 report.xlsx > report.csv
```

Require `oxcel/testing` in Minitest or RSpec suites:

```ruby
require "oxcel/testing"

# Minitest
include Oxcel::Testing::MinitestAssertions
assert_xlsx_sheet(bytes, "Orders")
assert_xlsx_rows(bytes, [%w[ID Name], [1, "Alice"]], sheet: "Orders")
assert_xlsx_column_format(bytes, 0, "@", sheet: "Orders")
assert_xlsx_equal(expected_bytes, actual_bytes, check_formulas: true, check_merged: true)

# RSpec
expect(bytes).to have_sheet("Orders").with_rows([%w[ID Name], [1, "Alice"]]).with_column_format(0, "@")
```

## Benchmarks

100,000 rows x 6 columns (mixed Japanese and ASCII text), measured in isolated child processes (OS max RSS via `getrusage`) on Ruby 4.0.10 (`arm64-darwin`).

Reproduce the full comparison locally:

```bash
BUNDLE_GEMFILE=bench/Gemfile bundle install
ROWS=100000 BUNDLE_GEMFILE=bench/Gemfile bundle exec ruby -Ilib bench/benchmark.rb
```

### Write

| Library | Wall time | Peak RSS | Allocations | vs `Oxcel.write` |
|---|---:|---:|---:|---|
| `Oxcel.write` (`constant_memory`) 0.3.1 | 0.341s | 29.0 MB | 900k | baseline |
| `Oxcel::Exporter` 0.3.1 | 0.406s | 29.1 MB | 1.00M | 1.2x slower |
| `fast_excel` (`constant_memory`) 0.6.1 | 0.716s | 32.4 MB | 830k | 2.1x slower, 1.1x RAM |
| `xlsxtream` (streaming, unstyled) 2.4.0 | 1.043s | 31.3 MB | 4.11M | 2.2x slower*, 1.3x RAM* |
| `write_xlsx` 1.15.5 | 2.596s | 252.5 MB | 9.84M | 7.6x slower, 8.7x RAM |
| `caxlsx` 4.5.0 | 4.602s | 162.4 MB | 5.19M | 13.5x slower, 5.6x RAM |
| `rubyXL` 3.4.43 | 13.326s | 1,633.4 MB | 39.42M | 39.1x slower, 56.3x RAM |

*\*`xlsxtream` ratio measured against `Oxcel.write` 0.6.1 (`0.474s`, `23.9 MB` RSS) on the same machine.*

### Read

| Library | Wall time | Peak RSS | Allocations | vs `Oxcel.each_row` |
|---|---:|---:|---:|---|
| `Oxcel.each_row` (XLSX stream) 0.3.1 | 0.153s | 29.4 MB | 400k | baseline |
| `simple_xlsx_reader` 5.1.0 | 1.625s | 36.3 MB | 21.25M | 10.6x slower, 1.2x RAM |
| `creek` (`simple_rows`) 2.6.3 | 2.822s | 634.3 MB | 32.76M | 18.4x slower, 21.6x RAM |
| `roo` (`each_row_streaming`) 4.0.0 | 5.240s | 148.6 MB | 19.96M | 34.2x slower, 5.1x RAM |
| `rubyXL` (`Parser.parse`) 3.4.43 | 10.356s | 1,595.1 MB | 41.24M | 67.7x slower, 54.3x RAM |

### Memory characteristics and client compatibility

- Writing (`constant_memory: false` vs `true`): `Oxcel.write` defaults to `constant_memory: false` so merged cells, charts, autofilters, and random-access cell writes work by default (~190 MB RSS for 100k rows). For large tabular exports, pass `constant_memory: true` (or set `Oxcel.configure { |c| c.constant_memory = true }`) to keep peak RSS flat at ~30 MB.
- Reading (`Oxcel.each_row`): `.xlsx` and `.xlsb` streaming reads process rows one at a time without buffering the worksheet grid, staying O(1) in row count for inline-string and numeric sheets. When a workbook uses a Shared String Table (`xl/sharedStrings.xml`), `calamine` retains unique shared strings in memory, so peak RSS scales with unique shared string count rather than total rows. For very large workbooks whose uncompressed `sheet*.xml` exceeds the default 256 MiB safety ceiling (e.g. 500k+ `inlineStr` rows), pass `max_uncompressed_size:` (or configure `Oxcel.config.max_uncompressed_size`).

#### Client compatibility (`constant_memory: true` vs `false`)

| Client | `constant_memory: false` (`sharedStrings`) | `constant_memory: true` (`inlineStr`) | Notes |
| --- | --- | --- | --- |
| Microsoft Excel (Windows / macOS / Web) | Full support | Full support | Recommended for both modes |
| Google Sheets | Full support | Full support | Imports both `sharedStrings` and `inlineStr` cleanly |
| LibreOffice Calc | Full support | Full support | Imports both cleanly |
| Apple Numbers | Full support | Full support | `sharedStrings` produces smaller files on repetitive text |
| Third-party parsers (`oxcel`, `calamine`, `openpyxl`, `roo`) | Full support | Full support | `inlineStr` avoids Shared String Table RAM overhead on read, at the cost of larger uncompressed `sheet*.xml` |

## Migrating from rubyXL, caxlsx, or roo

Opt-in compatibility adapters (`oxcel/compat/caxlsx` and `oxcel/compat/roo`), migration guides, and a streaming workbook diff (`Oxcel.diff`, with optional `check_formulas: true`, `check_merged: true`, and visual diff export via `diff.to_xlsx("diff.xlsx")`) support incremental migration:

- [Migrating from rubyXL](docs/MIGRATING_FROM_RUBYXL.md)
- [Migrating from caxlsx](docs/MIGRATING_FROM_CAXLSX.md)
- [Migrating from roo](docs/MIGRATING_FROM_ROO.md)

## Non-goals

Out of scope for `oxcel`:

- In-process Excel formula evaluation: `oxcel` reads cached formula values and reads or writes formula expressions, leaving recalculation to Excel or LibreOffice.
- Arbitrary OOXML DOM read-modify-write: for filling existing formatted reports, use `Oxcel::Template`; arbitrary mutation of existing workbooks (like `openpyxl` or `excelize`) is not planned.
- PivotTable generation and encrypted `.xlsx` writing: `oxcel` focuses on tabular exports, structured reports, template filling, and reading (including decrypting password-protected `.xlsx` and `.xlsb` inputs).

## Type definitions and development

Type signatures ship inside the gem with no runtime dependency on `sorbet-runtime`:

- Sorbet / Tapioca: [rbi/oxcel.rbi](rbi/oxcel.rbi) (imported via `bin/tapioca gem oxcel`). Note: RBI-only `T.type_alias` constants (`::Oxcel::CellValue`, `::Oxcel::PathLike`, `::Oxcel::FormatOption`, `::Oxcel::SheetSelector`, `::Oxcel::StyleOption`) are static type-checker definitions only and are not defined as Ruby constants at runtime under `sorbet-runtime`.
- RBS: [sig/oxcel.rbs](sig/oxcel.rbs)

Local test and lint commands:

```bash
bundle install
cargo test -p oxcel-core
cargo fmt --all -- --check
cargo clippy --workspace -- -D warnings
bundle exec rake test
rbs -r date -r time -I sig validate
```

See [CONTRIBUTING.md](CONTRIBUTING.md), [SECURITY.md](SECURITY.md), and [CHANGELOG.md](CHANGELOG.md). An agent skill for coding assistants is bundled at [skills/oxcel/SKILL.md](skills/oxcel/SKILL.md).
