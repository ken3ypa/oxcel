# Changelog

All notable changes to this project will be documented in this file.

## [0.1.0] - 2026-12-06

- Initial release combining Rust's `calamine` 0.39 (streaming reader for `.xlsx`, `.xlsm`, `.xlsb`, `.xls`, `.ods`) and `rust_xlsxwriter` 0.105 (`constant_memory` writer).
- Native Ruby type support (`Integer`, `Float`, `BigDecimal`, `Date`, `Time`, `Boolean`, `Oxcel.formula`, `Oxcel.link`, `Oxcel.cell`).
- In-memory reading via `Oxcel.open_bytes` and `IO`/`StringIO` inputs.
- Reusable styles, per-column `styles:`, `merge_range`, `autofilter`, `freeze_panes`, `column_widths`, `row_height`, `autofit`.
- Rails Railtie registering `:xlsx` MIME type and `render xlsx:` controller renderer.
