# Changelog

All notable changes to this project will be documented in this file.

## [0.1.0] - 2026-12-06

- Initial release combining Rust's `calamine` 0.39 and `rust_xlsxwriter` 0.105.
- **True O(1) `.xlsx` streaming reader** via `XlsxCellReader` (zero-copy `SharedString`, lazy `Enumerator#first` early-break support, ~30 MB flat Peak RSS on 100k rows).
- **Alba-inspired declarative `Oxcel::Resource` DSL** with pre-compiled extractors, conditional columns (`if:`), `params:`, multi-sheet composition (`write_to`), and batched constant-memory streaming.
- **Native Ruby types**: `Integer`, `Float`, `BigDecimal`, `Date` vs `Time` distinction, `Boolean`, `Oxcel.formula`, `Oxcel.link`, `Oxcel.cell`.
- **Reader metadata & flexibility**: `sheets_metadata`, `merged_regions`, `formulas` (sparse coordinate hash), `dimensions`, `Oxcel.open_bytes`, `IO`/`StringIO`/`Pathname`/extensionless `Tempfile` auto-detection, explicit `format:`.
- **B2B report writer features**: `page_setup` (landscape/portrait, A4/A3/Letter/B4/B5, `fit_to_pages`, `repeat_rows`, header/footer, print gridlines), `add_dropdown`, `add_note`, `protect`, `tab_color`, `gridlines`, individual borders, underline/strikethrough/indent/rotation/shrink/valign, `merge_range`, `autofilter`, `freeze_panes`, `autofit`.
- **Rails 8 Railtie**: registers `:xlsx` MIME type and `render xlsx:` supporting both `Oxcel::Resource` and procedural builders.
