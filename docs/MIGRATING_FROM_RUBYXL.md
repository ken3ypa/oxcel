# Migrating from `rubyXL` to `oxcel`

`rubyXL` parses and builds the entire workbook DOM as Ruby objects in memory. Even when you stream database rows with `find_in_batches` and call `GC.start`, every cell added via `ws.add_cell` stays referenced by the `Workbook` until `wb.write` completes — consuming **1.3–1.6 GB of RAM** on large exports or reads.

`oxcel` replaces `rubyXL` with Rust streaming engines (`rust_xlsxwriter` in `constant_memory: true` mode, `calamine` for streaming reads, and `oxcel-core` for template filling), keeping peak RSS around **~30 MB** while running **30–60x faster** and releasing Ruby's GVL.

---

## Choosing the Right `oxcel` API

Unlike `caxlsx` and `roo`, `oxcel` intentionally does not ship a `rubyXL` DOM compatibility adapter because random-access OOXML DOM mutation conflicts with constant-memory streaming. Instead, map each `rubyXL` use case directly to the matching `oxcel` API:

| Current `rubyXL` usage | Recommended `oxcel` replacement | Expected impact |
|---|---|---|
| Generating large tabular exports (`add_cell` in a loop) | `Oxcel.write(path, constant_memory: true)` or `Oxcel::Exporter` | ~1.3–1.6 GB → ~30 MB RSS, ~30–40x faster |
| Filling a designer-made `.xlsx` template with values & repeating rows | `Oxcel::Template.render` / `.render_bytes` | Preserves styles, logos, formulas, merged cells, print areas, and `<rPh>` furigana |
| Reading large `.xlsx` files (`RubyXL::Parser.parse`) | `Oxcel.each_row` / `Oxcel.each_hash` | ~1.6 GB → ~30 MB RSS, ~60x faster |
| Validating user-uploaded spreadsheets | `Oxcel::Schema` | Streaming validation with A1 error coordinates (`C14`) and annotated error workbooks |
| Arbitrary in-place OOXML DOM editing | Keep `rubyXL` (or switch to `Oxcel::Template`) | Arbitrary DOM mutation is an explicit non-goal of `oxcel` |

---

## 1. Migrating Large Exports (`find_in_batches` + `add_cell`)

### Before (`rubyXL`)

```ruby
require "rubyXL"
require "rubyXL/convenience_methods"

wb = RubyXL::Workbook.new
ws = wb[0]
ws.sheet_name = "Orders"

%w[ID Customer Amount OrderedOn].each_with_index do |header, col|
  cell = ws.add_cell(0, col, header)
  cell.change_font_bold(true)
end

row_idx = 1
Order.find_in_batches(batch_size: 500) do |records|
  GC.start # Does NOT free previously added cells held by `wb`

  records.each do |order|
    ws.add_cell(row_idx, 0, order.id)
    ws.add_cell(row_idx, 1, order.customer_name)
    ws.add_cell(row_idx, 2, order.amount)
    ws.add_cell(row_idx, 3, order.ordered_on)
    row_idx += 1
  end
end

wb.write("orders.xlsx")
```

### After (`Oxcel.write` with `constant_memory: true`)

```ruby
require "oxcel"

Oxcel.write("orders.xlsx", constant_memory: true, escape_formulas: true) do |wb|
  header_style = wb.add_style(bold: true)
  amount_style = wb.add_style(num_format: "#,##0", align: :right)
  date_style   = wb.add_style(num_format: "yyyy/mm/dd")

  wb.add_sheet("Orders") do |sheet|
    sheet.add_row(%w[ID Customer Amount OrderedOn], style: header_style)

    sheet.stream(Order.find_each, styles: [nil, nil, amount_style, date_style]) do |order|
      [order.id, order.customer_name, order.amount, order.ordered_on]
    end
  end
end
```

### After (Declarative `Oxcel::Exporter` with `fast_pluck true`)

If your columns map directly to database columns, `fast_pluck true` streams via `in_batches` + `pluck` without instantiating ActiveRecord models at all — eliminating both Excel-side and ActiveRecord-side memory bloat:

```ruby
class OrderExporter
  include Oxcel::Exporter

  sheet_name "Orders"
  constant_memory true
  escape_formulas true
  fast_pluck true
  freeze_header true

  header_style bold: true
  column :id, header: "ID", width: 10
  column :customer_name, header: "Customer", width: 24
  column :amount, header: "Amount", width: 14, num_format: "#,##0", align: :right
  column :ordered_on, header: "OrderedOn", width: 14, num_format: "yyyy/mm/dd"
end

OrderExporter.new(Order.all).save("orders.xlsx")
```

> [!NOTE]
> If your query uses heavy nested `preload` (e.g. `Customer.preload(properties: { orders: :milestones })`) or duplicating `JOIN`s, fix the query or switch to batched loading first — switching the Excel writer alone will not resolve ActiveRecord-side OOM.

---

## 2. Migrating Template Filling (`RubyXL::Parser.parse` + Cell Mutation)

### Before (`rubyXL`)

```ruby
wb = RubyXL::Parser.parse("templates/invoice.xlsx")
ws = wb[0]
ws[1][1].change_contents(invoice.customer_name)
ws[2][1].change_contents(invoice.issued_on.strftime("%Y/%m/%d"))

invoice.items.each_with_index do |item, idx|
  ws.insert_row(5 + idx) if idx > 0
  ws.add_cell(5 + idx, 0, item.name)
  ws.add_cell(5 + idx, 1, item.qty)
  ws.add_cell(5 + idx, 2, item.amount)
end

wb.write("invoice_out.xlsx")
```

### After (`Oxcel::Template`)

Put `{{customer.name}}`, `{{issued_on}}`, and a single repeating row `{{items.name}} | {{items.qty}} | {{items.amount}}` in `templates/invoice.xlsx`, then render in Rust without holding the GVL:

```ruby
Oxcel::Template.render(
  "templates/invoice.xlsx",
  {
    customer: { name: invoice.customer_name },
    issued_on: invoice.issued_on,
    items: invoice.items.map { |i| { name: i.name, qty: i.qty, amount: i.amount } }
  },
  to: "invoice_out.xlsx",
  escape_formulas: true
)
```

`Oxcel::Template` automatically shifts relative formulas, `<mergeCells>`, `<autoFilter>`, `<conditionalFormatting>`, `<dataValidations>`, and `_xlnm.Print_Area`, strips stale `calcChain.xml` so Excel recalculates on open, and preserves Japanese `<rPh>` furigana elements.

---

## 3. Migrating Large Reads (`RubyXL::Parser.parse`)

### Before (`rubyXL`)

```ruby
wb = RubyXL::Parser.parse("large_upload.xlsx")
ws = wb[0]
ws.each_with_index do |row, idx|
  next if idx == 0 || row.nil?

  values = row.cells.map { |c| c&.value }
  process_row(values)
end
```

### After (`Oxcel.each_row` / `Oxcel.each_hash`)

```ruby
Oxcel.each_hash("large_upload.xlsx", coerce_integers: true, symbolize_keys: true) do |row|
  process_row(row)
end
```

For user uploads that need header matching, type coercion, `zenkaku` normalization, and A1 error reporting, use `Oxcel::Schema` instead of hand-rolled row loops.

---

## API Mapping Quick Reference

| `rubyXL` | `oxcel` | Notes |
|---|---|---|
| `RubyXL::Workbook.new` + `wb.write(path)` | `Oxcel.write(path, constant_memory: true) { \|wb\| ... }` | Constant-memory streaming (~30 MB RSS) |
| `wb.stream.string` | `Oxcel.to_bytes(constant_memory: true) { \|wb\| ... }` | Binary `String` without GVL stalls |
| `wb[0].sheet_name = "Sales"` | `wb.add_sheet("Sales")` | Yields `Oxcel::Sheet` |
| `ws.add_cell(r, c, val)` | `sheet.add_row([...])` / `sheet.write_cell(r, c, val)` | Use `add_row` / `stream` in `constant_memory` mode |
| `cell.change_font_bold(true)` / `change_fill("1F4E78")` | `style = wb.add_style(bold: true, bg_color: "#1F4E78")` | Reusable style handle; leading `#` on hex colors |
| `cell.set_number_format("#,##0")` | `wb.add_style(num_format: "#,##0")` | Applied via `style:` or `styles:` |
| `ws.change_column_width(0, 24)` | `sheet.column_width(0, 24)` | 0-indexed column |
| `ws.merge_cells(0, 0, 0, 3)` | `sheet.merge_range(0, 0, 0, 3, "Title", style: s)` | 0-indexed; requires `constant_memory: false` or same-row merge |
| `RubyXL::Parser.parse(path)` | `Oxcel.each_row(path)` / `Oxcel.open(path)` | Streams `.xlsx` / `.xlsb` in O(1) per row |

---

## Verifying Parity with `Oxcel.diff`

During migration, run both implementations on the same fixture and verify cell-by-cell value, formula, and merged-region parity in O(1) memory:

```ruby
diff = Oxcel.diff(
  "legacy_rubyxl.xlsx",
  "new_oxcel.xlsx",
  check_formulas: true,
  check_merged: true
)
raise diff.to_s if diff.different?
```

Or from the terminal:

```bash
oxcel diff --formulas --merged legacy_rubyxl.xlsx new_oxcel.xlsx
```
