<div align="center">

# oxcel

**Blazing-fast, flat-memory Excel (`.xlsx`, `.xlsm`, `.xlsb`, `.xls`, `.ods`) reader & writer for Ruby — powered by Rust (`calamine` + `rust_xlsxwriter`).**

*True O(1) Streaming Read · Constant-Memory Write · Alba-Style Resource DSL · Sorbet & RBS Types*

[![CI](https://img.shields.io/github/actions/workflow/status/ken3ypa/oxcel/ci.yml?branch=main&style=for-the-badge&label=CI)](https://github.com/ken3ypa/oxcel/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/ken3ypa/oxcel?style=for-the-badge&label=Release)](https://github.com/ken3ypa/oxcel/releases)
[![Ruby](https://img.shields.io/badge/Ruby-%3E%3D%203.2-CC342D?style=for-the-badge&logo=ruby&logoColor=white)](https://www.ruby-lang.org/)
[![License: MIT](https://img.shields.io/github/license/ken3ypa/oxcel?style=for-the-badge)](LICENSE.txt)

<p>
  <a href="#why-oxcel">Why Oxcel</a> ·
  <a href="#benchmarks-100000-rows--6-cols">Benchmarks</a> ·
  <a href="#installation">Install</a> ·
  <a href="#quickstart">Quickstart</a> ·
  <a href="#migrating-from-caxlsx--roo">Migrating</a> ·
  <a href="#type-definitions-sorbet--tapioca--rbs">Types</a> ·
  <a href="CHANGELOG.md">Changelog</a>
</p>

</div>

> **Status:** Early `v0.1` release. The public API may evolve before `1.0`.

## Why Oxcel?

| Capability | `oxcel` | `caxlsx` | `roo` | `fast_excel` | `fast_xlsx` / `calx` |
|---|---|---|---|---|---|
| **Read + Write in one gem** | **Yes** | Write only | Read only | Write only | Separate gems |
| **Constant-memory XLSX write** | **Yes (~30 MB flat)** | No (DOM in RAM) | — | Yes | `fast_xlsx` |
| **True O(1) streaming XLSX read** | **Yes (~30 MB flat)** | — | Streaming XML (slow) | — | `calx` |
| **Declarative Resource DSL (Alba-style)** | **Yes (`Oxcel::Resource`)** | No | No | No | No |
| **Precompiled native gems (no Rust/C needed)** | **Yes (7 platforms)** | Pure Ruby | Pure Ruby | Compiles C | Yes |
| **B2B Print / Dropdown / Notes / Borders** | **Yes** | Partial | — | Partial | `fast_xlsx` |
| **Rails 8 Railtie (`render xlsx:`)** | **Yes** | Separate gem | No | No | No |

## Benchmarks (100,000 rows × 6 cols)

Measured in **isolated child processes** (`getrusage` OS `ru_maxrss`) on Ruby 4.0.10 (`arm64-darwin25`). Reproducible via `ROWS=100000 bundle exec ruby -Ilib bench/benchmark.rb`.

### Write (100,000 rows × 6 cols, Japanese + ASCII mixed)

| Library | Wall Time | Peak RSS | Ruby Allocations | vs `caxlsx` |
|---|---:|---:|---:|---|
| **`Oxcel.write` (`constant_memory: true`)** | **0.300s** | **30.1 MB** | 900k | **15.8x faster / 5.5x less RAM** |
| **`Oxcel::Resource` (declarative DSL)** | **0.364s** | **30.2 MB** | 1.00M | **13.0x faster / 5.5x less RAM** |
| `caxlsx` 4.5 (pure Ruby) | 4.720s | 166.9 MB | 5.19M | baseline |

### Read (100,000 rows × 6 cols)

| Library | Wall Time | Peak RSS | Ruby Allocations | vs `roo` |
|---|---:|---:|---:|---|
| **`Oxcel.each_row` (O(1) `.xlsx` stream)** | **0.155s** | **30.6 MB** | 400k | **35.9x faster / 6.1x less RAM** |
| `roo` 4.0 (`each_row_streaming`) | 5.568s | 186.5 MB | 19.96M | baseline |

---

## Installation

Add `oxcel` to your `Gemfile`:

```ruby
gem "oxcel"
```

Precompiled native gems are built for 7 platforms (`arm64-darwin`, `x86_64-darwin`, `x86_64-linux`, `aarch64-linux`, `x86_64-linux-musl`, `aarch64-linux-musl`, `x64-mingw-ucrt`) across Ruby 3.2–4.0, so no Rust toolchain is required at install time.

## Quickstart

### 1. Declarative Export (`Oxcel::Resource`, Alba-style)

Define reusable, testable Excel exporters with pre-compiled column extractors, conditional columns, print setup, and batched constant-memory streaming:

```ruby
class OrderExporter
  include Oxcel::Resource

  sheet_name "注文一覧"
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
  column :secret,     header: "内部メモ", if: ->(params) { params[:admin] }

  after_write do |sheet|
    sheet.add_row(["合計", nil, Oxcel.formula("=SUM(C2:C#{sheet.row_count})")])
  end
end

# Stream ActiveRecord batches directly to disk or memory
OrderExporter.new(Order.find_each, params: { admin: true }).save("orders.xlsx")
bytes = OrderExporter.new(Order.find_each).to_bytes

# Compose multiple Resources into a single multi-sheet workbook
Oxcel.write("monthly_report.xlsx", constant_memory: true) do |wb|
  OrderExporter.new(Order.find_each).write_to(wb)
  SummaryExporter.new(summaries).write_to(wb)
end
```

### 2. Rails Integration & Global Configuration

When Rails is present, `oxcel` automatically registers its Railtie (zero initializer boilerplate):

```ruby
# Optional global defaults (e.g. config/initializers/oxcel.rb)
Oxcel.configure do |config|
  config.coerce_integers = true
  config.default_date_format = "yyyy/mm/dd"
  config.default_datetime_format = "yyyy/mm/dd hh:mm:ss"
end

class OrdersController < ApplicationController
  def export
    render xlsx: OrderExporter.new(Order.find_each), filename: "orders_2026.xlsx"
  end
end
```

### 3. True O(1) Streaming Read (Files, `IO`, `StringIO`, ActiveStorage Bytes)

```ruby
# Lazy O(1) streaming — stops parsing immediately after 10 rows!
Oxcel.each_row("huge_1m_rows.xlsx", coerce_integers: true).first(10)

# Stream as hashes with symbolized keys (supports .xlsx, .xlsm, .xlsb, .xls, .ods)
Oxcel.each_hash("orders.xlsx", coerce_integers: true, symbolize_keys: true) do |row|
  # Native Ruby Date / Time / Integer / Float / Boolean / String
  puts "#{row[:id]}: #{row[:ordered_on].class}" # => Date
end

# Read directly from memory or uploaded Tempfile (even without .xlsx extension)
Oxcel.open_bytes(blob.download) do |reader|
  reader.sheets_metadata # => [{ name: "注文一覧", visibility: :visible, type: :worksheet }]
  reader.merged_regions  # => [[0, 0, 0, 5]]
  reader.formulas        # => { [4, 2] => "SUM(C3:C4)" }
end
```

### 4. Low-Level Procedural Writer & B2B Report Features

```ruby
Oxcel.write("invoice.xlsx") do |wb|
  header = wb.add_style(bold: true, bg_color: "#1F4E78", font_color: "#FFFFFF", border_bottom: :double)
  money  = wb.add_style(num_format: "#,##0", align: :right)

  wb.add_sheet("請求書") do |s|
    s.tab_color("#1F4E78")
    s.page_setup(orientation: :landscape, paper_size: :a4, fit_to_pages: [1, 0], header: "&C御請求書", footer: "&R&P / &N")
    s.merge_range(0, 0, 0, 3, "2026年12月 請求書", style: header)
    s.add_row(%w[品目 ステータス 金額 リンク], style: header)
    s.add_row(["保守費用", "未払い", 50_000, Oxcel.link("https://example.com", "詳細")], styles: [nil, nil, money, nil])
    s.add_row(["合計", nil, Oxcel.formula("=SUM(C3:C3)"), nil], styles: [nil, nil, money, nil])
    s.add_note(2, 0, "月末締め")
    s.add_dropdown(2, 1, 20, 1, %w[未払い 支払済 保留])
    s.protect(password: "secret")
  end
end
```

---

## Migrating from `caxlsx` / `roo`

`oxcel` includes a full migration toolkit so existing codebases can switch incrementally with zero guesswork:

- **Drop-in compatibility adapters** (opt-in):
  - `require "oxcel/compat/caxlsx"` → `Oxcel::Compat::Caxlsx::Package` (`workbook`, `styles.add_style`, `add_worksheet`, `add_row(..., types:, style:, height:)`, `merge_cells("A1:D1")`, `auto_filter=`, `sheet_view.pane`, `serialize`, `to_stream`)
  - `require "oxcel/compat/roo"` → `Oxcel::Compat::Roo::Excelx` & `Spreadsheet.open` (1-indexed `row(n)`, `cell(r, c)`, `first_row`/`last_row`, O(1) `each_row_streaming`, Roo 4.0-compatible `parse(headers: true)`)
- **O(1) Streaming Workbook Diff (`Oxcel.diff`)**: Compare legacy `caxlsx` vs new `oxcel` workbooks cell-by-cell in tests or shadow runs:
  ```ruby
  result = Oxcel.diff("legacy_caxlsx.xlsx", "new_oxcel.xlsx", tolerance: 1e-9)
  raise result.to_s if result.different?
  ```
- **Step-by-step guides**:
  - [Migrating from `caxlsx`](docs/MIGRATING_FROM_CAXLSX.md)
  - [Migrating from `roo`](docs/MIGRATING_FROM_ROO.md)

## Type Definitions (Sorbet / Tapioca & RBS)

`oxcel` ships first-party type definitions with zero runtime dependencies (no `sorbet-runtime` required):

- **Sorbet / Tapioca (`rbi/oxcel.rbi`)**: Bundled in the gem so `bin/tapioca gem oxcel` automatically imports strict Sorbet signatures for `Oxcel`, `Oxcel::Resource` (with `mixes_in_class_methods`), `Oxcel.diff`, and `Oxcel::Compat::*`.
- **RBS / Steep / Ruby LSP (`sig/oxcel.rbs`)**: Standard RBS signatures validated against Ruby's `rbs` CLI.

## Agent Skill

This repository bundles an Agent Skill at [`skills/oxcel/SKILL.md`](skills/oxcel/SKILL.md) so AI coding agents can write `Oxcel::Resource` exporters, streaming readers, and `caxlsx`/`roo` migrations accurately.

## Development

```bash
bundle install
bundle exec rake test
cargo clippy --manifest-path ext/oxcel/Cargo.toml -- -D warnings
rbs -r date -r time -I sig validate
ROWS=100000 bundle exec ruby -Ilib bench/benchmark.rb
```

See [CONTRIBUTING.md](CONTRIBUTING.md), [SECURITY.md](SECURITY.md), and [CHANGELOG.md](CHANGELOG.md).
