# Changelog

All notable changes to this project will be documented in this file.

## [Unreleased]

- **GVL release for multi-threaded Ruby (Puma / Sidekiq)**: Releases Ruby's GVL via `rb_thread_call_without_gvl2` during `Workbook#save`, `Workbook#to_bytes`, `Reader.open` / `open_bytes`, `Reader#read`, `Reader#dimensions`, `Reader#formulas`, and `Reader#merged_regions`.
- **Fixed file-descriptor leak on lazy enumerators**: `Oxcel.each_row(path)` and `Oxcel.each_hash(path)` without a block now wrap `Oxcel.open` in an `Enumerator` so early exits like `.first(10)` close the underlying reader immediately.
- **O(1) `Reader#dimensions` & `.xlsb` streaming**: `.xlsx` and `.xlsb` sheets now read declared dimension headers in O(1) (with safe fallback for missing/broken `<dimension>` tags), and `.xlsb` now supports constant-memory streaming in `each_row` / `each_hash`.
- **Formula-injection protection (`escape_formulas: true`)**: Prefixes strings starting with `=`, `+`, `-`, `@`, `\t`, or `\r` with `'` while preserving explicit `Oxcel.formula(...)` cells (available via `Oxcel.configure`, `Workbook.new`, `Oxcel::Resource`, and `Oxcel::Compat::Caxlsx::Package`).
- **Merged-cell value expansion (`expand_merged: true`)**: Propagates top-left merged-cell anchor values across merged regions in `read`, streaming `each_row`, `each_hash`, and `Oxcel::Compat::Roo` (supports `.xlsx`, `.xlsm`, `.xlsb`, and `.xls`).
- **Distinct `Oxcel::CellError` value object & millisecond timestamps**: Excel formula errors (`#DIV/0!`, `#N/A`, `#REF!`, etc.) now return `Oxcel::CellError` instead of Rust debug strings; `Time` read/write preserves millisecond precision.
- **Richer notes & range-based dropdowns**: `Sheet#add_note` accepts `author:`, `width:`, and `height:`; `Sheet#add_dropdown` accepts `Oxcel::Formula` / range reference strings via `allow_list_formula`.
- **Hardened compatibility adapters**: `Compat::Caxlsx` warns on unsupported style/validation options, supports range-based `formula1` and comment `author:`/`width:`/`height:`; `Compat::Roo` implements `pad_cells: true`, `allow_missing_headers: true`, `expand_merged: true`, and safe handling of empty sheets.
- **Multi-format fixture tests & scoped RBI/RBS drift verification**: Added `.ods`, `.xlsm`, `.xlsb`, `.xls`, `date1904`, broken `<dimension>`, and error-cell fixtures, and upgraded `TypesTest` to verify per-scope methods and keyword arguments via `Ripper` and `RBS::Parser`.

## [0.1.0] - 2026-12-06

- Initial release combining Rust's `calamine` 0.39 and `rust_xlsxwriter` 0.105 with zero non-native Ruby dependencies.
- **True O(1) `.xlsx` streaming reader** via `XlsxCellReader` (zero-copy `SharedString`, `Enumerable` inclusion, lazy `Enumerator#first` early-break support, deterministic `Reader#close` / `closed?` auto-closed on block exit, ~30 MB flat Peak RSS on 100k rows).
- **Declarative `Oxcel::Resource` DSL** with pre-compiled extractors, `columns` shorthand, conditional columns (`if:`), `params:`, `after_write` hooks (e.g. `SUM` total rows), `save`/`to_file`/`to_bytes`, multi-sheet composition (`write_to`), and batched constant-memory streaming.
- **Global configuration (`Oxcel.configure` / `Oxcel.config`)** for `coerce_integers`, `constant_memory`, `default_date_format`, and `default_datetime_format`.
- **Native Ruby types & utilities**: `Integer`, `Float`, `BigDecimal`, `Date` vs `Time` distinction, `Boolean`, `Oxcel.formula`, `Oxcel.link`, `Oxcel.cell`, `Oxcel::A1` coordinate helpers, value-object equality (`==`/`eql?`/`hash`), and readable `#inspect`.
- **Reader metadata & flexibility**: `sheets_metadata`, `merged_regions`, `formulas` (sparse coordinate hash), `dimensions`, `Oxcel.open_bytes`, `IO`/`StringIO`/`Pathname`/extensionless `Tempfile` auto-detection, explicit `format:`.
- **Report and formatting features**: `page_setup` (landscape/portrait, A4/A3/Letter/B4/B5, `fit_to_pages`, `repeat_rows`, header/footer, print gridlines), `column_width`, `add_dropdown`, `add_note`, `protect`, `tab_color`, `gridlines`, individual borders, underline/strikethrough/indent/rotation/shrink/valign, `merge_range`, `autofilter`, `freeze_panes`, `autofit`.
- **Zero-config Rails 7/8 Railtie**: auto-loaded when Rails is present; registers `:xlsx` MIME type and `render xlsx:` supporting both `Oxcel::Resource` and procedural builders.
- **Migration toolkit** (lazy-loaded via `autoload`): `Oxcel::Compat::Caxlsx`, `Oxcel::Compat::Roo`, O(1) streaming `Oxcel.diff`, and migration guides (`docs/MIGRATING_FROM_CAXLSX.md`, `docs/MIGRATING_FROM_ROO.md`).
- **First-party type definitions & Agent Skill**: bundled Sorbet / Tapioca `rbi/oxcel.rbi`, Ruby `sig/oxcel.rbs` (guarded by reflection drift tests), and `skills/oxcel/SKILL.md`.
