# Migrating from `caxlsx` (`axlsx`) to `oxcel`

`oxcel` replaces `caxlsx`'s in-memory DOM writer with Rust's `rust_xlsxwriter` (`constant_memory: true`), cutting peak RSS to a flat ~30 MB and speeding up 100k-row exports by ~15x.

You can migrate in **two safe phases**:

1. **Phase 1 (Drop-in adapter + diff verification)**: Switch to `Oxcel::Compat::Caxlsx::Package` and verify parity against your existing `caxlsx` output with `Oxcel.diff`.
2. **Phase 2 (Idiomatic Oxcel)**: Move to `Oxcel.write` / `Oxcel::Resource` for declarative exporters, batched FFI streaming (`add_rows` / `stream`), and full formatting support.

---

## Phase 1: Drop-in Adapter (`Oxcel::Compat::Caxlsx`)

Require the opt-in adapter and swap `Axlsx::Package` for `Oxcel::Compat::Caxlsx::Package`:

```ruby
# Before (caxlsx)
require "axlsx"

package = Axlsx::Package.new
package.use_shared_strings = true
header = package.workbook.styles.add_style(
  b: true,
  bg_color: "1F4E78",
  fg_color: "FFFFFF",
  alignment: { horizontal: :center }
)
package.workbook.add_worksheet(name: "Orders") do |sheet|
  sheet.add_row(["ID", "Customer"], style: header, types: %i[string string])
  sheet.add_row([1, "Alice"], types: %i[string string])
end
bytes = package.to_stream.read
```

```ruby
# After (Phase 1: Oxcel::Compat::Caxlsx)
require "oxcel/compat/caxlsx"

package = Oxcel::Compat::Caxlsx::Package.new
package.use_shared_strings = true
header = package.workbook.styles.add_style(
  b: true,
  bg_color: "1F4E78",
  fg_color: "FFFFFF",
  alignment: { horizontal: :center }
)
package.workbook.add_worksheet(name: "Orders") do |sheet|
  sheet.add_row(["ID", "Customer"], style: header, types: %i[string string])
  sheet.add_row([1, "Alice"], types: %i[string string])
end
bytes = package.to_stream.read
```

### Verify Output Parity with `Oxcel.diff`

Run both writers in a test or shadow job and compare them cell-by-cell in O(1) memory:

```ruby
result = Oxcel.diff("legacy_caxlsx.xlsx", "new_oxcel.xlsx", tolerance: 1e-9)
raise result.to_s if result.different?
```

`Oxcel.diff` streams both files in lockstep, ignores trailing `nil` differences by default (`ignore_trailing_nils: true`), and reports exact A1 coordinates (`Orders!C42`) when anything diverges.

---

## Phase 2: Idiomatic `oxcel`

### API Mapping

| `caxlsx` | `oxcel` (Native) | Notes |
|---|---|---|
| `Axlsx::Package.new` + `pkg.serialize(path)` | `Oxcel.write(path, constant_memory: true) { |wb| ... }` | Flat ~30 MB RSS even at 1M rows |
| `pkg.to_stream.read` | `Oxcel.to_bytes(constant_memory: true) { |wb| ... }` | Returns binary `String` directly |
| `wb.add_worksheet(name: "S1")` | `wb.add_sheet("S1")` | Yields `Oxcel::Sheet` |
| `wb.styles.add_style(b: true, fg_color: "FFFFFF", bg_color: "1F4E78", sz: 12, format_code: "#,##0")` | `wb.add_style(bold: true, font_color: "#FFFFFF", bg_color: "#1F4E78", font_size: 12, num_format: "#,##0")` | Leading `#` on hex colors |
| `alignment: { horizontal: :right, vertical: :center, wrap_text: true }` | `align: :right, valign: :center, text_wrap: true` | Flat keyword options |
| `border: { style: :thin, color: "000000", edges: [:bottom] }` | `border_bottom: :thin, border_color: "#000000"` | Per-edge or `border:` for all 4 sides |
| `sheet.add_row(vals, style: [s1, s2])` | `sheet.add_row(vals, styles: [s1, s2])` | `style:` = whole row, `styles:` = per column |
| `sheet.add_row(vals, types: %i[string string])` | Coerce values in Ruby (`val.to_s`) or use `Oxcel::Resource` | Preserves leading zeros (e.g. `"00123"`) |
| `sheet.merge_cells("A1:D1")` | `sheet.merge_range(0, 0, 0, 3, "Title", style: s)` | **0-indexed** `(first_row, first_col, last_row, last_col)` |
| `sheet.auto_filter = "A1:D10"` | `sheet.autofilter(0, 0, 9, 3)` | **0-indexed** |
| `sheet.sheet_view.pane { |p| p.state = :frozen; p.y_split = 1 }` | `sheet.freeze_panes(1, 0)` | Row/col count to freeze |
| `sheet.add_comment(ref: "A2", text: "Note")` | `sheet.add_note(1, 0, "Note")` | **0-indexed** |
| `sheet.add_data_validation("B2:B20", type: :list, formula1: '"A,B"')` | `sheet.add_dropdown(1, 1, 19, 1, %w[A B])` | **0-indexed** |
| Repeated `sheet.add_row` in a loop | `sheet.stream(relation.find_each) { |r| [...] }` or `Oxcel::Resource` | Batches 1,024 rows per Rust FFI call |

### Declarative Export with `Oxcel::Resource`

For ActiveRecord / service exports, `Oxcel::Resource` eliminates boilerplate while keeping flat memory:

```ruby
class StoreCodeExporter
  include Oxcel::Resource

  sheet_name "店舗コード"
  constant_memory true
  freeze_header true

  column :name, header: "店舗名(必須)", width: 28
  column :code, header: "店舗コード(英数字・ハイフン)", width: 28 do |store|
    store.external_system_code.to_s
  end
end

bytes = StoreCodeExporter.new(stores.find_each).to_bytes
```

---

## Key Gotchas to Watch Out For

1. **0-indexed coordinates**: Native `Oxcel::Sheet` methods (`write_cell`, `merge_range`, `autofilter`, `row_height`, `add_note`, `add_dropdown`) are **0-indexed**. (`Oxcel::Compat::Caxlsx` accepts A1 strings like `"A1:D1"`.)
2. **`constant_memory: true` ordering rules**:
   - Rows are flushed sequentially to a temp buffer as you advance to the next row.
   - Set `row_height(row, h)` **before** writing the next row, and avoid going backward to earlier rows.
   - Features that require random access across the sheet (`autofit`, `merge_range` on already-flushed rows, `add_note` on flushed rows) require `constant_memory: false` (pass `Oxcel::Compat::Caxlsx::Package.new(constant_memory: false)` or `wb.add_sheet("Report", constant_memory: false)`).
3. **Hex colors**: Native `wb.add_style` expects `"#RRGGBB"` or `"#RGB"` (6-digit or 3-digit hex). `Oxcel::Compat::Caxlsx` automatically normalizes caxlsx's `"FFFFFF"` and 8-digit ARGB `"FF1F4E78"` to `"#FFFFFF"` / `"#1F4E78"`.
4. **String preservation (`types: :string`)**: In `caxlsx`, `types: %i[string string]` prevents numeric-looking codes like `"00123"` from becoming numbers. In `oxcel`, Ruby `String` values are always written as Excel strings—just ensure the value is a `String` (`.to_s`) rather than an `Integer`.
5. **Sorbet / Tapioca (`# typed: strict`)**: `oxcel` ships `rbi/oxcel.rbi` in the gem. Run `bin/tapioca gem oxcel` and Tapioca automatically imports full Sorbet signatures for `Oxcel`, `Oxcel::Resource`, `Oxcel.diff`, and `Oxcel::Compat::Caxlsx`.
