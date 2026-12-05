# Changelog

All notable changes to this project will be documented in this file.

## [0.1.0] - 2026-12-06

- Initial release combining Rust's `calamine` 0.39 and `rust_xlsxwriter` 0.105 with zero non-native Ruby dependencies.
- **True O(1) `.xlsx` streaming reader** via `XlsxCellReader` (zero-copy `SharedString`, `Enumerable` inclusion, lazy `Enumerator#first` early-break support, deterministic `Reader#close` / `closed?` auto-closed on block exit, ~30 MB flat Peak RSS on 100k rows).
- **Alba-inspired declarative `Oxcel::Resource` DSL** with pre-compiled extractors, `columns` shorthand, conditional columns (`if:`), `params:`, `after_write` hooks (e.g. `SUM` total rows), `save`/`to_file`/`to_bytes`, multi-sheet composition (`write_to`), and batched constant-memory streaming.
- **Global configuration (`Oxcel.configure` / `Oxcel.config`)** for `coerce_integers`, `constant_memory`, `default_date_format`, and `default_datetime_format`.
- **Native Ruby types & utilities**: `Integer`, `Float`, `BigDecimal`, `Date` vs `Time` distinction, `Boolean`, `Oxcel.formula`, `Oxcel.link`, `Oxcel.cell`, `Oxcel::A1` coordinate helpers, value-object equality (`==`/`eql?`/`hash`), and readable `#inspect`.
- **Reader metadata & flexibility**: `sheets_metadata`, `merged_regions`, `formulas` (sparse coordinate hash), `dimensions`, `Oxcel.open_bytes`, `IO`/`StringIO`/`Pathname`/extensionless `Tempfile` auto-detection, explicit `format:`.
- **B2B report writer features**: `page_setup` (landscape/portrait, A4/A3/Letter/B4/B5, `fit_to_pages`, `repeat_rows`, header/footer, print gridlines), `column_width`, `add_dropdown`, `add_note`, `protect`, `tab_color`, `gridlines`, individual borders, underline/strikethrough/indent/rotation/shrink/valign, `merge_range`, `autofilter`, `freeze_panes`, `autofit`.
- **Zero-config Rails 7/8 Railtie**: auto-loaded when Rails is present; registers `:xlsx` MIME type and `render xlsx:` supporting both `Oxcel::Resource` and procedural builders.
- **Migration toolkit** (lazy-loaded via `autoload`): `Oxcel::Compat::Caxlsx`, `Oxcel::Compat::Roo`, O(1) streaming `Oxcel.diff`, and migration guides (`docs/MIGRATING_FROM_CAXLSX.md`, `docs/MIGRATING_FROM_ROO.md`).
- **First-party type definitions & Agent Skill**: bundled Sorbet / Tapioca `rbi/oxcel.rbi`, Ruby `sig/oxcel.rbs` (guarded by reflection drift tests), and `skills/oxcel/SKILL.md`.
