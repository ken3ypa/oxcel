# Changelog

All notable changes to this project will be documented in this file.

## [Unreleased]

## [0.7.0] - 2026-12-26

### Added

- Add Ruby 4.1 to the CI test matrix (`ubuntu-latest` and `macos-latest`) and update `ruby/setup-ruby` pin to latest `v1`.
- Add `pad_to: :auto`, `time_format:` (`:iso8601` or `strftime` string), and `format_cell:` callable options to `Oxcel::Reader#to_csv` for single-call rectangular CSV exports and custom cell formatting.
- Add `Oxcel::Reader#column_formats` and `#cell_formats` (pure-Rust OOXML `xl/styles.xml` + worksheet `<cols>`/`<c>` metadata extraction in `oxcel-core`), plus `assert_xlsx_column_format`, `assert_xlsx_cell_format`, `SheetMatcher#with_column_format`, and `#with_cell_format` in `oxcel/testing`.
- Add `types:` option (`:auto`, `:string`, `:integer`, `:float`, `:boolean`, single symbol or per-column array) to `Oxcel::Sheet#add_row`, `#add_rows`, and `#stream` across both `constant_memory: true` and `false` modes without silent non-numeric coercion to `0`.
- Add `max_rows:` streaming row-limit guard to `Oxcel::Reader#each_row`, `#each_hash`, `Oxcel.each_row`, and `Oxcel.each_hash`, raising `Oxcel::RowLimitError < Oxcel::Error`.
- Add `Oxcel::SheetNotFoundError < Oxcel::Error` for out-of-range sheet indices, missing CLI sheet names, and empty workbooks instead of leaking raw `IndexError`/`ArgumentError`.
- Add `stream: true` option to Rails `render xlsx:` (`Oxcel::Rails`) to write workbooks to a temporary file and stream 64 KB chunks via a Rack body (with RFC 5987 UTF-8 `Content-Disposition`, `Content-Length`, and automatic temp-file cleanup on `close` or error), and forward write policy options (`large_integers:`, `on_truncate:`, `strict:`) to `builder:` / callable targets.
- Add `max_uncompressed_size:` keyword parity across `Oxcel::Schema` (`import`, `import_bytes`, `each_valid_row`, `each_valid_row_bytes`), matching all other read APIs.
- Add `docs/MIGRATING_FROM_RUBYXL.md` migration guide and add `xlsxtream` to `bench/Gemfile`, `bench/benchmark.rb`, and `README.md` comparison tables.
- Add Japanese era date coercion (和暦: `令和`/`平成`/`昭和`/`大正`/`明治`, including `元年` and short forms `R6.12.12`, `H31/4/30`, `S64.1.7`, `T15.12.25`, `M45.7.30` with strict era date-range validation) in `Oxcel::Schema`.
- Add accounting and Japanese invoice numeric formats (`▲1,200`, `△1,200`, `(1,200)` / `（1,200）`, and trailing `円` under `strip_currency: true`) across `:integer`, `:float`, and `:decimal` columns in `Oxcel::Schema`.
- Add real-world generator dialect tests (`test/realworld_excel_patterns_test.rb`) covering namespace-prefixed `x:worksheet` / leading-slash `/xl/...` rels, uncached formulas, phonetic `<rPh>` shared strings, and Excel's 1900-02-29 serial date quirk.

### Fixed

- Use `require` instead of `require_relative` to load the compiled native extension in `lib/oxcel.rb` for RubyGems 4.2 compatibility.
- Fix `Oxcel::Schema` header matching and cell coercion for Japanese `Alt+Enter` multiline headers (e.g. `"注文\n番号"` matching `header: "注文番号"` without collapsing English `"Order\nCode"`) and invisible characters (`\u200B`, `\u200C`, `\u2060`, `\uFEFF`).
- Fix ZIP preflight compression ratio guard (`MAX_ZIP_COMPRESSION_RATIO`) falsely rejecting legitimate large repetitive worksheets (raised default ratio ceiling from 200 to 500, and honor explicit `max_uncompressed_size:` overrides while still rejecting zip bombs and enforcing byte ceilings).

## [0.6.1] - 2026-12-12

### Added

- Add `Oxcel::Workbook#with_write_policies(escape_formulas:, large_integers:, on_truncate:)` for exception-safe scoped policy overrides, backed by an internal `WritePolicy` single-source-of-truth resolver shared across `Workbook`, `Template`, and `Exporter`.
- Add pure-Rust `TimeOfDay` and `Duration` serial conversion helpers in `oxcel-core` (`serial_to_time_of_day_parts`, `time_of_day_parts_to_serial`, `serial_to_duration_usec`, `duration_usec_to_serial`) with `proptest` bijection proofs (`crates/oxcel-core/tests/value_proptest.rs`) and expand `mutants.yml` to cover `value.rs` on a weekly schedule.
- Add structural cross-API invariant suites (`test/structural_invariants_test.rb`, expanded `test/cross_api_invariant_test.rb`, and `Method#parameters` policy-kwarg drift guards in `test/types_test.rb`), plus independent ZIP/XML verification in `bench/correctness_benchmark.rb`.

### Fixed

- Fix `Oxcel::Exporter#write_to(workbook)` ignoring `strict:`, `large_integers:`, and `on_truncate:` policies when writing into an existing workbook.
- Fix `Oxcel::TimeOfDay` losing microsecond precision and rolling `23:59:59.999999` up to `1900-01-01 00:00:00 UTC` on read.
- Fix `Oxcel::Schema::Result#error_workbook` dropping original source rows when required headers are missing, no headers match, or `max_errors` truncates error collection.
- Fix `Oxcel::Schema.import(..., duplicate_headers: :last)` selecting the first matching column instead of the rightmost column (now matching `Oxcel.each_hash`).
- Fix `Oxcel::Schema.import(..., strict: true)` falsely rejecting distinct exact Japanese headers with parenthetical suffixes (e.g. `金額` alongside `金額（税込）`).
- Fix `Oxcel::Duration.new` ignoring negative `min:`/`sec:`/`usec:` components (now preserving negative sign consistently and raising `ArgumentError` on mixed positive/negative signs).
- Fix `Oxcel::Schema` signed numeric string roundtrip (e.g. `column :code, in: %w[-1 +2]`) by allowing plain signed numbers (`[+-]\d+(\.\d+)?`) through `needs_formula_escape` while keeping all formula injection triggers neutralized.

## [0.6.0] - 2026-12-12

### Added

- Add `Oxcel::TimeOfDay` and `Oxcel::Duration` value types for Excel pure time cells (`serial < 1.0`, eliminating `1899-12-31` leaks) and elapsed durations (`[h]:mm`, e.g. `26:00`, `32:15:45`), with full write/read roundtrip and CSV formatting support.
- Add configurable ZIP decompression ceiling `max_uncompressed_size:` (default 256 MiB) on `Oxcel.config`, `Oxcel::Reader.new` / `.from_bytes`, `Oxcel.open` / `.open_bytes` / `.sheet_names` / `.read` / `.each_row` / `.each_hash`, and `Oxcel.diff` / `Oxcel::Diff.compare`.
- Add streaming `Oxcel::Reader#to_csv` (with `io:`, `pad_to:`, `separator:`, `expand_merged:`), `Oxcel::Compat::Roo::Sheet#to_csv` / `Excelx#to_csv`, and optional `pad_to:` right-padding on `Reader#each_row` and `Oxcel.each_row`.
- Add `Oxcel::Sheet#column_style` (`NativeWriter#set_column_format`) and `text_format: true` shorthand on `Oxcel::Schema.column`, applying column-level `<col style="..."/>` formatting in generated templates so Excel preserves leading zeros (e.g. `"001"`) in blank data rows.
- Add `constant_memory: true` vs `false` client compatibility matrix and `sorbet-runtime` RBI type-alias note in `README.md`, plus automated RBI hygiene regression tests (`test/production_feedback_test.rb`).

### Fixed

- Fix 41+ Sorbet 5002 errors in `rbi/oxcel.rbi` by fully qualifying all `::Oxcel::CellValue`, `::Oxcel::PathLike`, `::Oxcel::FormatOption`, `::Oxcel::SheetSelector`, and `::Oxcel::StyleOption` references.
- Fix Tapioca dropping `sig` definitions on block-taking methods by adding explicit `&block` parameters across `Oxcel` (`configure`, `open`, `open_bytes`, `write`, `to_bytes`), `Workbook` (`add_sheet`, `with_escape_formulas`), `Reader#each_hash`, `Testing::Helpers.with_reader`, `Compat::Roo`, and `Compat::Caxlsx`.

## [0.5.0] - 2026-12-12

### Added

- Add zero-silent-data-loss policies: `Oxcel::DataLossError`, `Oxcel::DuplicateHeaderError`, `large_integers: :float | :string | :raise` (`|n| > 2^53`), `on_truncate: :truncate | :warn | :raise` (`> 32,767` UTF-16 units), `duplicate_headers: :last | :raise`, `strict_sheet: true`, and the `strict: true` bundle across `Writer`, `Template`, `Exporter`, `Reader#each_hash`, and `Schema`.
- Add `Oxcel::Schema.import_bytes` and `Oxcel::Schema.each_valid_row_bytes`.
- Add cross-row streaming `unique: true` / `unique: :case_insensitive` constraint to `Oxcel::Schema.column`.
- Add `Oxcel::Schema::Result#error_workbook` and `#write_error_workbook` to export an annotated `.xlsx` with red-highlighted error cells, A1 cell notes, and an `_Errors` summary sheet with `=HYPERLINK(...)` jumps.
- Add I18n-ready structured error codes (`Issue#code`, `Issue#params`, `Issue#format_message`) and built-in `:en` / `:ja` catalogs via `Oxcel::Schema::Messages` (zero `ActiveSupport` dependency) plus `Oxcel.config.locale` and `Schema.locale`.
- Add `Oxcel::Diff::Result#to_xlsx` and `#to_xlsx_bytes` to export a visual diff workbook with `Diff Summary` hyperlinks and color-coded per-sheet diff tabs with Left/Right notes.
- Add multi-gem adversarial correctness benchmark (`bench/correctness_benchmark.rb`) and `formula_shift_proptest` / `cross_api_invariant_test` suites.

### Fixed

- Fix `Oxcel::Template` formula tokenization and shifting across mixed Unicode, dotted sheet names, and range references, plus ST_Xstring `_xHHHH_` and `\r`/`\r\n` normalization consistency across Writer and Template.

## [0.3.1] - 2026-12-12

### Added

- Split Ruby-independent spreadsheet core (`crypto`, `reader`, `template`, `error`, `fuzz_tests`) into a pure-Rust `crates/oxcel-core` workspace crate with structured `thiserror` error types (`TemplateError`, `OpenError`) and public API docs.
- Add OOXML/OPC structural oracle (`test/support/ooxml_oracle.rb`), differential 2D-grid & multi-sheet/OOXML-parts `proptest` suites, `#[cfg(kani)]` bounded model checking proofs, cross-path differential tests (Reader / Streaming / `Compat::Roo` / Writer / Exporter / Schema / `Compat::Caxlsx`), GC stress suite (`rake test:gc_stress`), and LibreOffice roundtrip + formula recalculation CI job.
- Add hero banner (`docs/assets/hero.jpg`) and refreshed top-level README presentation.

### Fixed

- Fix `Oxcel::Template` formula rewriting corrupting external workbook references with quoted sheet names (e.g. `[1]'Sales, 2026'!B2`).

## [0.3.0] - 2026-12-07

### Breaking changes

- Rename `Oxcel::Resource` to `Oxcel::Exporter` (`lib/oxcel/exporter.rb`) and `Oxcel::CellError` to `Oxcel::ErrorValue`.
- Nest validation and diff result types under their modules: `Oxcel::Schema::Result` / `Oxcel::Schema::Issue` (0-indexed `row`/`col`, 1-indexed `#row_number`, and `#cell_ref`) and `Oxcel::Diff::Result` / `Oxcel::Diff::CellDiff` (replacing `#sheet_names_match?` with `#sheets_match?` and `#sheet_types_match?`, and removing `Diff.col_index_to_letters`).
- Rename `Sheet#insert_image` to `Sheet#add_image`, style number-format option to `num_format:` (removing `format:`), and `Schema.column` regex option to `pattern:`.
- Split `strip_currency:` from `strip_commas:` in `Schema.column`.
- Change `Oxcel::Template.render` output path argument to keyword `to:` (`Template.render(template, data = {}, to:, escape_formulas: nil)`).
- Reject vertical-only alignment keywords (`:top`, `:bottom`, `:vcenter`, `:middle`) in `align:` (use `valign:` instead).

### Changed

- Split `ext/oxcel/src/template.rs` into 7 submodules under `ext/oxcel/src/template/` with single-pass worksheet planning, and consolidated Rust helpers across `writer.rs`, `rich.rs`, `reader.rs`, and `crypto.rs`.
- Split Ruby internals into `lib/oxcel/schema/{result,coercer,header_matcher,template_builder,importer}.rb`, `lib/oxcel/input.rb`, and `lib/oxcel/callable.rb`, replacing `instance_variable_get` with explicit `Workbook#with_escape_formulas`, `Workbook#add_sheet(..., hidden:)`, and `Sheet#hidden`.
- Add `Send` bounds and `rb_thread_check_ints` before releasing the GVL, and replace `Arc<[u8]>` copy with zero-copy `SharedBytes(Arc<Vec<u8>>)` in `NativeReader`.

### Fixed

- Fix `Compat::Caxlsx`, `Compat::Roo`, and `Diff` standalone `require_relative` paths, `Symbol#to_proc` handling in `Exporter` and `Schema`, and `ActionController::Parameters`-like `params:` handling.
- Fix `Schema` 2-digit year ambiguity, TZ/AM-PM validation, non-finite `Float`/`Rational` decimal coercion, `max_errors: 0` handling, `default:` coercion, `header_row` upper bound, `in:` range validation, and unmatched optional-only headers.
- Fix `Exporter` ActiveRecord `fast_pluck` / `find_each` safety with `includes`, `references`, and primary-keyless models.
- Harden `reader.rs` ZIP preflight, dense `Range` cell-count limits, Gregorian/ISO/leap-second/negative-serial date handling, `Data::Int` consistency when `coerce_integers: false`, GVL-free streaming start-column resolution, and `crypto.rs` spin/salt/integrity limits.
- Fix `writer.rs` hyperlink formula escaping (`file:///` -> `file://`), `SheetMeta` row tracking and failed-`save` recovery, `align`/`valign` hash-order independence, single-segment and control-character `RichText` handling, `ErrorValue` round-tripping, and unbound `Style` owner checks.
- Fix `template` quadratic XML/placeholder scans, validated cell ref parsing, `1,048,576` row-limit errors, external workbook reference guards, 0-row `<tableParts>` (including header-row tables) and VML `<v:shape>` cleanup, single-cell comment `ref` mapping on repeating rows, and hyperlink `location` / array formula / sheet-qualified range shifting.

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

[Unreleased]: https://github.com/ken3ypa/oxcel/compare/v0.7.0...HEAD
[0.7.0]: https://github.com/ken3ypa/oxcel/compare/v0.6.1...v0.7.0
[0.6.1]: https://github.com/ken3ypa/oxcel/compare/v0.6.0...v0.6.1
[0.6.0]: https://github.com/ken3ypa/oxcel/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/ken3ypa/oxcel/compare/v0.3.1...v0.5.0
[0.3.1]: https://github.com/ken3ypa/oxcel/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/ken3ypa/oxcel/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/ken3ypa/oxcel/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/ken3ypa/oxcel/releases/tag/v0.1.0
