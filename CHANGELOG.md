# Changelog

All notable changes to this project will be documented in this file.

## [Unreleased]

## [0.2.0] - 2026-12-06

### Breaking changes

- Raise the minimum supported Ruby version to 3.3 (`>= 3.3.0`).

### Added

- Pure-Rust MS-OFFCRYPTO decryption (`password:` option) using RustCrypto (`aes`, `cbc`, `ecb`, `sha1`, `sha2`, `zeroize`) and `cfb`. Supports ECMA-376 Agile AES-128/192/256-CBC (SHA-1/256/384/512) and Standard AES-128/192/256-ECB (SHA-1) across `Oxcel.open`, `open_bytes`, `read`, `each_row`, `each_hash`, `Oxcel::Schema`, `Oxcel::Compat::Roo`, and `oxcel` CLI (`--password-env`).
- Bidirectional `Oxcel::Schema` to generate formatted `.xlsx` upload templates (required/optional headers, dropdown validations with automatic hidden-sheet spill past Excel's 255-byte limit, header notes, column widths, number formats) and stream-validate uploads with automatic header-row detection, full-width digit/currency normalization, comma stripping, type coercion, and A1-coordinate `Oxcel::ImportError` reporting.
- Rust-backed `.xlsx` template fill engine (`Oxcel::Template`) for `{{scalar}}`, `{{nested.key}}`, and repeating `{{items.col}}` table rows without holding Ruby's GVL. Preserves styles, embedded logos, borders, and print settings while shifting per-row relative formulas, stripping stale `calcChain.xml`, and updating `<mergeCells>`, `<autoFilter>`, `<conditionalFormatting>`, `<dataValidations>`, `<dimension>`, and `_xlnm.Print_Area`.
- Visual and formatting APIs: `Sheet#insert_image` (file/bytes/IO, scaling, `fit_to_cell`), `Sheet#add_table` (native Excel tables), `Sheet#add_chart` (column, bar, line, pie, area, scatter), `Sheet#add_conditional_format` (cell, text, formula, data bar, 2/3-color scales, duplicate, blank), `Oxcel.rich_text`, and CJK-aware `Sheet#autofit(cjk: true)` (also works with `constant_memory: true`).
- `oxcel` CLI (`inspect`, `head`, `diff`, `to-csv`, `version`), structural `Oxcel.diff` options (`check_formulas:`, `check_merged:`), and `oxcel/testing` assertions and matchers for Minitest and RSpec.
- Formula-injection protection (`escape_formulas: true`) prefixing strings starting with `=`, `+`, `-`, `@`, `\t`, or `\r` with `'` while leaving explicit `Oxcel.formula(...)` cells intact.
- Merged-cell value expansion (`expand_merged: true`) backed by an O(1) anchor / O(active) sweep-line `MergeTracker` across `.xlsx`, `.xlsm`, `.xlsb`, and `.xls` in `read`, `each_row`, `each_hash`, and `Oxcel::Compat::Roo`.
- `preserve_leading_empty: true` for exact Excel row alignment, ActiveRecord zero-model-instantiation `fast_pluck: true` in `Oxcel::Resource`, `Oxcel::CellError` value objects for Excel formula errors, millisecond `Time` round-tripping, note options (`author:`, `width:`, `height:`), and range-based dropdowns (`allow_list_formula`).
- O(1) `Reader#dimensions` for `.xlsx` and `.xlsb` sheets (with fallback for missing or broken `<dimension>` tags) and constant-memory `.xlsb` streaming in `each_row` / `each_hash`.
- Deterministic Rust and Ruby fuzz/property test suites (`ext/oxcel/src/fuzz_tests.rs`, `test/fuzz_property_test.rb`), multi-format fixtures (`.ods`, `.xlsm`, `.xlsb`, `.xls`, `date1904`, broken `<dimension>`, error cells), scoped RBI/RBS drift checks, strict Rust workspace lints, `cargo-deny`, and an isolated source-gem packaging smoke job in CI.

### Changed

- Release Ruby's GVL via `rb_thread_call_without_gvl2` during `Workbook#save`, `Workbook#to_bytes`, `Reader.open` / `open_bytes`, `Reader#read`, `Reader#dimensions`, `Reader#formulas`, `Reader#merged_regions`, and `Oxcel::Template.render_bytes`.
- Declare `bigdecimal` and `csv` explicitly as runtime dependencies in `oxcel.gemspec` for Ruby 3.4+.
- Harden `Oxcel::Compat::Caxlsx` (unsupported option warnings, range-based `formula1`, comment `author:`/`width:`/`height:`) and `Oxcel::Compat::Roo` (`pad_cells: true`, `allow_missing_headers: true`, `expand_merged: true`, `password:`, `coerce_integers:`, safe empty-sheet handling).

### Fixed

- Close reader file descriptors immediately when blockless `Oxcel.each_row` and `Oxcel.each_hash` enumerators stop early (for example via `.first(10)`).
- Enforce resource caps against malformed inputs: limit merged-cell expansion to 10,000,000 cells, limit template ZIP entry/archive decompression to 256 MiB / 512 MiB, and limit `EncryptionInfo` stream reads to 1 MiB.
- Fix over 250 edge-case and OOXML specification compliance bugs across the Rust extension (`crypto`, `reader`, `writer`, `format`, `rich`, `template`), Ruby DSL (`Schema`, `Resource`, `Template`, `Sheet`, `Workbook`, `A1`, `Diff`, `CLI`, Rails renderer), compatibility adapters, and RBS/RBI type definitions (#6, #8, #9, #10, #11, #12, #13, #14, #15).

## [0.1.0] - 2026-12-06

- Initial release combining Rust's `calamine` 0.39 and `rust_xlsxwriter` 0.105 with zero non-native Ruby dependencies.
- True O(1) `.xlsx` streaming reader via `XlsxCellReader` (zero-copy `SharedString`, `Enumerable` inclusion, lazy `Enumerator#first` early-break support, deterministic `Reader#close` / `closed?` auto-closed on block exit, ~30 MB flat Peak RSS on 100k rows).
- Declarative `Oxcel::Resource` DSL with pre-compiled extractors, `columns` shorthand, conditional columns (`if:`), `params:`, `after_write` hooks (e.g. `SUM` total rows), `save`/`to_file`/`to_bytes`, multi-sheet composition (`write_to`), and batched constant-memory streaming.
- Global configuration (`Oxcel.configure` / `Oxcel.config`) for `coerce_integers`, `constant_memory`, `default_date_format`, and `default_datetime_format`.
- Native Ruby types & utilities: `Integer`, `Float`, `BigDecimal`, `Date` vs `Time` distinction, `Boolean`, `Oxcel.formula`, `Oxcel.link`, `Oxcel.cell`, `Oxcel::A1` coordinate helpers, value-object equality (`==`/`eql?`/`hash`), and readable `#inspect`.
- Reader metadata & flexibility: `sheets_metadata`, `merged_regions`, `formulas` (sparse coordinate hash), `dimensions`, `Oxcel.open_bytes`, `IO`/`StringIO`/`Pathname`/extensionless `Tempfile` auto-detection, explicit `format:`.
- Report and formatting features: `page_setup` (landscape/portrait, A4/A3/Letter/B4/B5, `fit_to_pages`, `repeat_rows`, header/footer, print gridlines), `column_width`, `add_dropdown`, `add_note`, `protect`, `tab_color`, `gridlines`, individual borders, underline/strikethrough/indent/rotation/shrink/valign, `merge_range`, `autofilter`, `freeze_panes`, `autofit`.
- Zero-config Rails 7/8 Railtie: auto-loaded when Rails is present; registers `:xlsx` MIME type and `render xlsx:` supporting both `Oxcel::Resource` and procedural builders.
- Migration toolkit (lazy-loaded via `autoload`): `Oxcel::Compat::Caxlsx`, `Oxcel::Compat::Roo`, O(1) streaming `Oxcel.diff`, and migration guides (`docs/MIGRATING_FROM_CAXLSX.md`, `docs/MIGRATING_FROM_ROO.md`).
- First-party type definitions & Agent Skill: bundled Sorbet / Tapioca `rbi/oxcel.rbi`, Ruby `sig/oxcel.rbs` (guarded by reflection drift tests), and `skills/oxcel/SKILL.md`.

[Unreleased]: https://github.com/ken3ypa/oxcel/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/ken3ypa/oxcel/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/ken3ypa/oxcel/releases/tag/v0.1.0
