<div align="center">

<img src="docs/assets/hero.jpg" alt="oxcel — Fast, low-memory Excel for Ruby, powered by Rust" width="100%" />

<br />

# oxcel

**Stop waking up to OOM-killed Sidekiq workers just because someone clicked *"Export to Excel"*.**

*One native Ruby gem — powered by Rust — to read, write, fill, validate, diff, and decrypt spreadsheets without melting RAM or blocking Puma.*

[![CI](https://img.shields.io/github/actions/workflow/status/ken3ypa/oxcel/ci.yml?branch=main&label=CI)](https://github.com/ken3ypa/oxcel/actions/workflows/ci.yml)
[![Gem Version](https://img.shields.io/gem/v/oxcel)](https://rubygems.org/gems/oxcel)
[![Release](https://img.shields.io/github/v/release/ken3ypa/oxcel?label=Release)](https://github.com/ken3ypa/oxcel/releases)
[![Ruby](https://img.shields.io/badge/Ruby-%3E%3D%203.3-CC342D)](https://www.ruby-lang.org/)
[![License: MIT](https://img.shields.io/github/license/ken3ypa/oxcel)](LICENSE.txt)

[Capabilities](#capabilities) · [Installation](#installation) · [Exporting](#exporting-spreadsheets) · [Templates](#filling-existing-xlsx-templates) · [Reading](#reading-spreadsheets-and-encrypted-workbooks) · [Benchmarks](#benchmarks) · [Migration](#migrating-from-caxlsx-or-roo)

</div>

---

> **TL;DR — Why `oxcel`?**
> - **15.8× faster** writes than `caxlsx` on 100,000 rows — in **~30 MB peak RSS** (constant memory).
> - **35.9× faster** reads than `roo`, with O(1) streaming and sweep-line merged-cell expansion.
> - **Zero GVL stalls** — I/O, AES decryption, XML serialization, and template rendering all run off Ruby's GVL so Puma & Sidekiq keep flying.
> - **One gem instead of four** — replaces `roo`, `caxlsx`, `rubyXL`, and shell-out password-decryption scripts, backed by Rust (`calamine`, `rust_xlsxwriter`, and RustCrypto).
>
> *Early `v0.3` release. The public API may evolve before `1.0`.*

## Contents

- [Capabilities](#capabilities)
- [Installation](#installation)
- [Exporting spreadsheets](#exporting-spreadsheets)
- [Validating uploads and generating templates](#validating-uploads-and-generating-templates)
- [Filling existing xlsx templates](#filling-existing-xlsx-templates)
- [Reading spreadsheets and encrypted workbooks](#reading-spreadsheets-and-encrypted-workbooks)
- [Custom reports, visuals, and CJK autofit](#custom-reports-visuals-and-cjk-autofit)
- [Rails integration and configuration](#rails-integration-and-configuration)
- [CLI and test helpers](#cli-and-test-helpers)
- [Benchmarks](#benchmarks)
- [Migrating from caxlsx or roo](#migrating-from-caxlsx-or-roo)
- [Non-goals](#non-goals)
- [Type definitions and development](#type-definitions-and-development)

## Capabilities

| Task | API | Details |
|---|---|---|
| Export large datasets | `Oxcel::Exporter` | Declarative DSL, `constant_memory: true` (~30 MB RSS at 100k rows), ActiveRecord `fast_pluck true`, `escape_formulas: true`, Rails `render xlsx:` |
| Upload templates and validation | `Oxcel::Schema` | Generates formatted `.xlsx` templates (dropdowns with automatic hidden-sheet spill past 255 bytes, header notes) and stream-validates uploads with A1 error coordinates (`C14`) |
| Fill designer `.xlsx` templates | `Oxcel::Template` | Replaces `{{key}}` / `{{nested.key}}` and expands repeating `{{items.col}}` rows while shifting per-row formulas, `mergeCells`, `autoFilter`, `conditionalFormatting`, `dataValidations`, and `_xlnm.Print_Area` |
| Stream-read spreadsheets | `Oxcel.each_row`, `each_hash`, `open` | Reads `.xlsx`, `.xlsm`, `.xlsb`, `.xls`, and `.ods` with O(1) streaming for `.xlsx`/`.xlsb`, O(1) `dimensions`, and sweep-line `expand_merged: true` |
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

Precompiled native `.gem` packages are published to RubyGems and attached to [GitHub Releases](https://github.com/ken3ypa/oxcel/releases) for 7 platforms (`arm64-darwin`, `x86_64-darwin`, `x86_64-linux`, `aarch64-linux`, `x86_64-linux-musl`, `aarch64-linux-musl`, and `x64-mingw-ucrt`) across Ruby 3.3, 3.4, and 4.0. Bundler and RubyGems select the matching platform gem automatically, so no Rust toolchain is required on application servers or Docker images.

To install a specific precompiled package downloaded from GitHub Releases:

```bash
gem install oxcel-0.3.0-arm64-darwin.gem
```

To build from source via Bundler (requires Rust 1.89+):

```ruby
gem "oxcel", github: "ken3ypa/oxcel"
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

Custom blocks (`column(:customer) { |order| order.customer.name }`) fall back automatically to batched streaming (`Order.find_each`, unless the relation has a custom `order`/`limit`/`offset`/`group` or no primary key). Multiple exporters can share one workbook via `write_to`:

```ruby
Oxcel.write("monthly_report.xlsx", constant_memory: true, escape_formulas: true) do |workbook|
  OrderExporter.new(Order.all).write_to(workbook)
  SummaryExporter.new(summaries).write_to(workbook)
end
```

## Validating uploads and generating templates

`Oxcel::Schema` defines an import contract once. The same class generates a formatted `.xlsx` template (styled required/optional headers, notes, column widths, number formats, and dropdowns that automatically spill to a hidden sheet when choices exceed Excel's 255-byte limit) and stream-validates user uploads with A1 error coordinates.

Header matching runs in two passes: exact normalized headers first (so pairs like `"金額（税抜）"` and `"金額（税込）"` never collide), then parenthetical-stripped matching for headers like `"注文番号（必須）"`.

```ruby
class OrderImportSchema
  include Oxcel::Schema

  sheet_name "Orders"
  header_row :auto
  expand_merged true

  column :order_code, header: "Order Code", aliases: ["注文番号"], required: true, pattern: /\AORD-\d+\z/, width: 18
  column :status, header: "Status", required: true, in: %w[Open Paid Hold], width: 14
  column :amount, header: "Amount", type: :integer, required: true, min: 0, strip_commas: true, strip_currency: true, normalize_zenkaku: true, num_format: "#,##0", width: 14
  column :ordered_on, header: "Order Date", type: :date, num_format: "yyyy/mm/dd", width: 14
end

template_bytes = OrderImportSchema.template_bytes

result = OrderImportSchema.import(
  uploaded_file,
  password: params[:password],
  max_errors: 100
)

if result.valid?
  Order.insert_all(result.rows)
else
  result.errors.each do |error|
    puts "#{error.cell_ref} (#{error.column}): #{error.message}"
  end
end
```

For large files where you want to process valid rows in constant memory, stream with `OrderImportSchema.each_valid_row(uploaded_file, on_error: ->(errors, line) { ... }) { |row, line| ... }`.

## Filling existing xlsx templates

`Oxcel::Template` fills designer-made `.xlsx` templates in Rust without holding the GVL, preserving logos, borders, column widths, number formats, and print settings.

Placeholders use `{{key}}` and `{{nested.key}}` for scalars, and `{{items.field}}` inside a repeating template row. When repeating rows expand or collapse, `oxcel` updates relative row formulas on the repeating row (while preserving `$` absolute references), strips stale cached `<v>` values and `calcChain.xml` so Excel recalculates cleanly, ignores Japanese Excel `<rPh>` furigana runs, and shifts `<mergeCells>`, `<autoFilter>`, `<conditionalFormatting>`, `<dataValidations>`, `<dimension>`, and `workbook.xml` `_xlnm.Print_Area`.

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

## Reading spreadsheets and encrypted workbooks

```ruby
# Lazy O(1) streaming read (stops after 10 rows and closes the file handle)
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

Notes on reader behavior:

- Pure Excel dates return `Date`. Datetimes return UTC `Time` with millisecond precision because Excel stores wall-clock timestamps without a timezone offset.
- Excel formula error cells (`#DIV/0!`, `#N/A`, `#REF!`, etc.) return `Oxcel::ErrorValue` so they remain distinct from strings.
- `Reader#dimensions` reads the sheet header in O(1) for `.xlsx` and `.xlsb`, falling back to a range scan only when the header is missing or ambiguous, or for `.xls` and `.ods`.
- Opening a password-protected workbook without `password:` raises `Oxcel::FileError`. Passing `password:` on an unencrypted file opens it normally.

## Custom reports, visuals, and CJK autofit

Use `Oxcel.write` or `Oxcel.to_bytes` directly when building multi-sheet dashboards or formatted reports:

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

`sheet.autofit(cjk: true)` tracks full-width CJK, numeric, date, and hyperlink display widths during writes, so it also works with `constant_memory: true`. `sheet.add_dropdown` accepts either an inline array of strings or a range formula (`Oxcel.formula("=Lists!$A$1:$A$100")`).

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

`render xlsx:` buffers the compressed workbook via `to_bytes` and sends it with `send_data`. For very large exports, generate the file in a background job with `save(path)` and upload it to object storage instead of buffering the download in a web worker.

Global defaults can be configured in `config/initializers/oxcel.rb`:

```ruby
Oxcel.configure do |config|
  config.coerce_integers = true
  config.escape_formulas = true
  config.default_date_format = "yyyy/mm/dd"
  config.default_datetime_format = "yyyy/mm/dd hh:mm:ss"
end
```

## CLI and test helpers

Inspect, preview, diff, or convert spreadsheets from the terminal. For password-protected files, pass the password via an environment variable (`--password-env`) so it never appears in shell history:

```bash
oxcel inspect report.xlsx
oxcel head -n 20 --expand-merged report.xlsx
oxcel head --password-env EXCEL_PASSWORD protected.xlsx
oxcel diff --formulas --merged legacy.xlsx migrated.xlsx
oxcel to-csv report.xlsx > report.csv
```

Require `oxcel/testing` in Minitest or RSpec suites:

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
| Oxcel::Exporter | 0.364s | 30.2 MB | 1.00M | 13.0x faster, 5.5x less RAM |
| caxlsx 4.5 | 4.720s | 166.9 MB | 5.19M | baseline |

### Read

| Library | Wall time | Peak RSS | Allocations | vs roo |
|---|---:|---:|---:|---|
| Oxcel.each_row (XLSX stream) | 0.155s | 30.6 MB | 400k | 35.9x faster, 6.1x less RAM |
| roo 4.0 (each_row_streaming) | 5.568s | 186.5 MB | 19.96M | baseline |

## Migrating from caxlsx or roo

Opt-in compatibility adapters (`oxcel/compat/caxlsx` and `oxcel/compat/roo`) and a streaming workbook diff (`Oxcel.diff`, with optional `check_formulas: true` and `check_merged: true`) support incremental migration:

- [Migrating from caxlsx](docs/MIGRATING_FROM_CAXLSX.md)
- [Migrating from roo](docs/MIGRATING_FROM_ROO.md)

## Non-goals

To keep `oxcel` fast, memory-predictable, and small enough to maintain, the following are intentionally out of scope:

- In-process Excel formula evaluation: `oxcel` reads cached formula values and reads or writes formula expressions, leaving recalculation to Excel or LibreOffice.
- Arbitrary OOXML DOM read-modify-write: for filling existing formatted reports, use `Oxcel::Template`; full arbitrary mutation of existing workbooks (like `openpyxl` or `excelize`) is not planned.
- PivotTable generation and encrypted `.xlsx` writing: `oxcel` focuses on tabular exports, structured reports, template filling, and reading (including decrypting password-protected `.xlsx` and `.xlsb` inputs).

## Type definitions and development

Type signatures are bundled in the gem with no runtime dependency on `sorbet-runtime`:

- Sorbet / Tapioca: [rbi/oxcel.rbi](rbi/oxcel.rbi) (imported via `bin/tapioca gem oxcel`)
- RBS: [sig/oxcel.rbs](sig/oxcel.rbs)

Local test and lint commands:

```bash
bundle install
bundle exec rake test
cargo fmt --all -- --check
cargo clippy --manifest-path ext/oxcel/Cargo.toml -- -D warnings
rbs -r date -r time -I sig validate
```

See [CONTRIBUTING.md](CONTRIBUTING.md), [SECURITY.md](SECURITY.md), and [CHANGELOG.md](CHANGELOG.md). An agent skill for coding assistants is bundled at [skills/oxcel/SKILL.md](skills/oxcel/SKILL.md).
