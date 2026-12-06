# typed: true

# Hand-authored Sorbet / Tapioca type definitions exported by the `oxcel` gem.
# Tapioca automatically imports `rbi/**/*.rbi` when running `bin/tapioca gem oxcel`.

module Oxcel
  VERSION = T.let(T.unsafe(nil), ::String)

  CellValue = T.type_alias { T.nilable(T.any(::String, ::Integer, ::Float, T::Boolean, ::Date, ::Time, ::Oxcel::CellError)) }
  SheetSelector = T.type_alias { T.nilable(T.any(::String, ::Symbol, ::Integer)) }
  FormatOption = T.type_alias { T.nilable(T.any(::String, ::Symbol)) }
  StyleOption = T.type_alias { T.nilable(T.any(::Oxcel::Style, T::Hash[T.any(::Symbol, ::String), T.untyped])) }

  class Error < ::StandardError; end
  class FileError < ::Oxcel::Error; end
  class ClosedWorkbookError < ::Oxcel::Error; end

  class Configuration
    sig { void }
    def initialize; end

    sig { returns(T::Boolean) }
    def coerce_integers; end

    sig { params(val: T::Boolean).returns(T::Boolean) }
    def coerce_integers=(val); end

    sig { returns(T::Boolean) }
    def constant_memory; end

    sig { params(val: T::Boolean).returns(T::Boolean) }
    def constant_memory=(val); end

    sig { returns(T::Boolean) }
    def escape_formulas; end

    sig { params(val: T::Boolean).returns(T::Boolean) }
    def escape_formulas=(val); end

    sig { returns(::String) }
    def default_date_format; end

    sig { params(val: ::String).returns(::String) }
    def default_date_format=(val); end

    sig { returns(::String) }
    def default_datetime_format; end

    sig { params(val: ::String).returns(::String) }
    def default_datetime_format=(val); end

    sig { returns(::String) }
    def inspect; end
  end

  module A1
    sig { params(index: ::Integer).returns(::String) }
    def self.col_to_letters(index); end

    sig { params(letters: T.any(::String, ::Symbol)).returns(::Integer) }
    def self.letters_to_col(letters); end

    sig { params(row: ::Integer, col: ::Integer).returns(::String) }
    def self.format_cell(row, col); end

    sig { params(ref: ::String).returns([::Integer, ::Integer]) }
    def self.parse_cell(ref); end

    sig { params(range_str: ::String).returns([::Integer, ::Integer, ::Integer, ::Integer]) }
    def self.parse_range(range_str); end
  end

  class Formula
    sig { params(expression: T.untyped).void }
    def initialize(expression); end

    sig { returns(::String) }
    def expression; end

    sig { returns(::String) }
    def _oxcel_formula; end

    sig { returns(::String) }
    def to_s; end

    sig { params(other: T.untyped).returns(T::Boolean) }
    def ==(other); end

    sig { params(other: T.untyped).returns(T::Boolean) }
    def eql?(other); end

    sig { returns(::Integer) }
    def hash; end

    sig { returns(::String) }
    def inspect; end
  end

  class Hyperlink
    sig { params(url: T.untyped, text: T.untyped).void }
    def initialize(url, text = T.unsafe(nil)); end

    sig { returns(::String) }
    def url; end

    sig { returns(T.nilable(::String)) }
    def text; end

    sig { returns(::String) }
    def _oxcel_url; end

    sig { returns(T.nilable(::String)) }
    def _oxcel_text; end

    sig { params(other: T.untyped).returns(T::Boolean) }
    def ==(other); end

    sig { params(other: T.untyped).returns(T::Boolean) }
    def eql?(other); end

    sig { returns(::Integer) }
    def hash; end

    sig { returns(::String) }
    def inspect; end
  end

  class Cell
    sig { params(value: T.untyped, style: T.nilable(::Oxcel::Style)).void }
    def initialize(value, style: T.unsafe(nil)); end

    sig { returns(T.untyped) }
    def value; end

    sig { returns(T.nilable(::Oxcel::Style)) }
    def style; end

    sig { returns(T.untyped) }
    def _oxcel_cell_value; end

    sig { returns(T.nilable(::Integer)) }
    def _oxcel_cell_style_id; end

    sig { params(other: T.untyped).returns(T::Boolean) }
    def ==(other); end

    sig { params(other: T.untyped).returns(T::Boolean) }
    def eql?(other); end

    sig { returns(::Integer) }
    def hash; end

    sig { returns(::String) }
    def inspect; end
  end

  class Style
    sig { params(id: ::Integer, workbook: T.nilable(::Oxcel::Workbook)).void }
    def initialize(id, workbook = T.unsafe(nil)); end

    sig { returns(::Integer) }
    def id; end

    sig { returns(T.nilable(::Oxcel::Workbook)) }
    def workbook; end

    sig { params(other: T.untyped).returns(T::Boolean) }
    def ==(other); end

    sig { params(other: T.untyped).returns(T::Boolean) }
    def eql?(other); end

    sig { returns(::Integer) }
    def hash; end

    sig { returns(::String) }
    def inspect; end
  end

  class CellError
    sig { params(code: T.untyped).void }
    def initialize(code); end

    sig { returns(::String) }
    def code; end

    sig { returns(::String) }
    def to_s; end

    sig { params(other: T.untyped).returns(T::Boolean) }
    def ==(other); end

    sig { params(other: T.untyped).returns(T::Boolean) }
    def eql?(other); end

    sig { returns(::Integer) }
    def hash; end

    sig { returns(::String) }
    def inspect; end
  end

  class Reader
    include ::Enumerable
    extend T::Generic

    Elem = type_member { { fixed: T::Array[CellValue] } }

    sig { params(bytes: ::String, format: FormatOption).returns(::Oxcel::Reader) }
    def self.from_bytes(bytes, format: T.unsafe(nil)); end

    sig { params(path_or_io: T.untyped, format: FormatOption).void }
    def initialize(path_or_io, format: T.unsafe(nil)); end

    sig { returns(T.nilable(::String)) }
    def path; end

    sig { returns(NilClass) }
    def close; end

    sig { returns(T::Boolean) }
    def closed?; end

    sig { returns(T::Array[::String]) }
    def sheet_names; end

    sig { returns(T::Array[T::Hash[::Symbol, T.untyped]]) }
    def sheets_metadata; end

    sig { params(sheet: SheetSelector).returns(T.nilable([::Integer, ::Integer])) }
    def dimensions(sheet = T.unsafe(nil)); end

    sig { params(sheet: SheetSelector).returns(T::Array[[::Integer, ::Integer, ::Integer, ::Integer]]) }
    def merged_regions(sheet = T.unsafe(nil)); end

    sig { params(sheet: SheetSelector).returns(T::Hash[[::Integer, ::Integer], ::String]) }
    def formulas(sheet = T.unsafe(nil)); end

    sig do
      params(
        sheet: SheetSelector,
        coerce_integers: T.nilable(T::Boolean),
        expand_merged: T::Boolean
      ).returns(T::Array[T::Array[CellValue]])
    end
    def read(sheet = T.unsafe(nil), coerce_integers: T.unsafe(nil), expand_merged: T.unsafe(nil)); end

    sig do
      params(
        sheet: SheetSelector,
        coerce_integers: T.nilable(T::Boolean),
        skip_empty: T::Boolean,
        expand_merged: T::Boolean,
        block: T.nilable(T.proc.params(row: T::Array[CellValue]).void)
      ).returns(T::Enumerator[T::Array[CellValue]])
    end
    def each_row(
      sheet = T.unsafe(nil),
      coerce_integers: T.unsafe(nil),
      skip_empty: T.unsafe(nil),
      expand_merged: T.unsafe(nil),
      &block
    ); end

    sig do
      params(
        sheet: SheetSelector,
        coerce_integers: T.nilable(T::Boolean),
        skip_empty: T::Boolean,
        expand_merged: T::Boolean,
        block: T.nilable(T.proc.params(row: T::Array[CellValue]).void)
      ).returns(T::Enumerator[T::Array[CellValue]])
    end
    def each(
      sheet = T.unsafe(nil),
      coerce_integers: T.unsafe(nil),
      skip_empty: T.unsafe(nil),
      expand_merged: T.unsafe(nil),
      &block
    ); end

    sig do
      params(
        sheet: SheetSelector,
        headers: T.nilable(T::Array[T.untyped]),
        coerce_integers: T.nilable(T::Boolean),
        symbolize_keys: T::Boolean,
        skip_empty: T::Boolean,
        expand_merged: T::Boolean,
        block: T.nilable(T.proc.params(row: T::Hash[T.any(::String, ::Symbol), CellValue]).void)
      ).returns(T::Enumerator[T::Hash[T.any(::String, ::Symbol), CellValue]])
    end
    def each_hash(
      sheet = T.unsafe(nil),
      headers: T.unsafe(nil),
      coerce_integers: T.unsafe(nil),
      symbolize_keys: T.unsafe(nil),
      skip_empty: T.unsafe(nil),
      expand_merged: T.unsafe(nil),
      &block
    ); end

    sig { returns(::String) }
    def inspect; end
  end

  class Sheet
    BATCH_SIZE = T.let(T.unsafe(nil), ::Integer)

    sig { returns(::String) }
    def name; end

    sig { returns(::Integer) }
    def row_count; end

    sig do
      params(
        values: T::Array[T.untyped],
        style: StyleOption,
        styles: T.nilable(T::Array[T.untyped])
      ).returns(T.self_type)
    end
    def add_row(values, style: T.unsafe(nil), styles: T.unsafe(nil)); end

    sig do
      params(
        values: T::Array[T.untyped],
        style: StyleOption,
        styles: T.nilable(T::Array[T.untyped])
      ).returns(T.self_type)
    end
    def <<(values, style: T.unsafe(nil), styles: T.unsafe(nil)); end

    sig do
      params(
        enum: T::Enumerable[T.untyped],
        style: StyleOption,
        styles: T.nilable(T::Array[T.untyped])
      ).returns(T.self_type)
    end
    def add_rows(enum, style: T.unsafe(nil), styles: T.unsafe(nil)); end

    sig do
      params(
        enum: T::Enumerable[T.untyped],
        style: StyleOption,
        styles: T.nilable(T::Array[T.untyped]),
        block: T.nilable(T.proc.params(item: T.untyped).returns(T::Array[T.untyped]))
      ).returns(T.self_type)
    end
    def stream(enum, style: T.unsafe(nil), styles: T.unsafe(nil), &block); end

    sig { params(row: ::Integer, col: ::Integer, value: T.untyped, style: StyleOption).returns(T.self_type) }
    def write_cell(row, col, value, style: T.unsafe(nil)); end

    sig do
      params(
        first_row: ::Integer,
        first_col: ::Integer,
        last_row: ::Integer,
        last_col: ::Integer,
        text: T.untyped,
        style: StyleOption
      ).returns(T.self_type)
    end
    def merge_range(first_row, first_col, last_row, last_col, text = T.unsafe(nil), style: T.unsafe(nil)); end

    sig { params(first_row: ::Integer, first_col: ::Integer, last_row: ::Integer, last_col: ::Integer).returns(T.self_type) }
    def autofilter(first_row, first_col, last_row, last_col); end

    sig { params(col: ::Integer, width: ::Numeric).returns(T.self_type) }
    def column_width(col, width); end

    sig { params(widths: T.nilable(::Numeric)).returns(T.self_type) }
    def column_widths(*widths); end

    sig { params(row: ::Integer, height: ::Numeric).returns(T.self_type) }
    def row_height(row, height); end

    sig { params(row: ::Integer, col: ::Integer).returns(T.self_type) }
    def freeze_panes(row, col = T.unsafe(nil)); end

    sig { returns(T.self_type) }
    def autofit; end

    sig { params(hex: ::String).returns(T.self_type) }
    def tab_color(hex); end

    sig { params(visible: T::Boolean).returns(T.self_type) }
    def gridlines(visible); end

    sig { params(password: T.nilable(::String)).returns(T.self_type) }
    def protect(password: T.unsafe(nil)); end

    sig do
      params(
        row: ::Integer,
        col: ::Integer,
        text: ::String,
        author: T.nilable(::String),
        width: T.nilable(::Integer),
        height: T.nilable(::Integer)
      ).returns(T.self_type)
    end
    def add_note(row, col, text, author: T.unsafe(nil), width: T.unsafe(nil), height: T.unsafe(nil)); end

    sig do
      params(
        first_row: ::Integer,
        first_col: ::Integer,
        last_row: ::Integer,
        last_col: ::Integer,
        values: T.any(T::Array[T.untyped], ::Oxcel::Formula, ::String),
        input_title: T.nilable(::String),
        input_message: T.nilable(::String),
        error_message: T.nilable(::String)
      ).returns(T.self_type)
    end
    def add_dropdown(
      first_row,
      first_col,
      last_row,
      last_col,
      values,
      input_title: T.unsafe(nil),
      input_message: T.unsafe(nil),
      error_message: T.unsafe(nil)
    ); end

    sig { params(options: T.untyped).returns(T.self_type) }
    def page_setup(**options); end

    sig { returns(::String) }
    def inspect; end
  end

  class Workbook
    sig do
      params(
        constant_memory: T.nilable(T::Boolean),
        default_date_format: T.nilable(::String),
        default_datetime_format: T.nilable(::String),
        escape_formulas: T.nilable(T::Boolean)
      ).void
    end
    def initialize(
      constant_memory: T.unsafe(nil),
      default_date_format: T.unsafe(nil),
      default_datetime_format: T.unsafe(nil),
      escape_formulas: T.unsafe(nil)
    ); end

    sig { returns(T::Boolean) }
    def closed?; end

    sig { params(options: T.untyped).returns(::Oxcel::Style) }
    def add_style(**options); end

    sig do
      params(
        name: T.any(::String, ::Symbol),
        constant_memory: T::Boolean,
        block: T.nilable(T.proc.params(sheet: ::Oxcel::Sheet).void)
      ).returns(::Oxcel::Sheet)
    end
    def add_sheet(name = T.unsafe(nil), constant_memory: T.unsafe(nil), &block); end

    sig { params(path: T.any(::String, ::Pathname)).void }
    def save(path); end

    sig { returns(::String) }
    def to_bytes; end

    sig { returns(::String) }
    def inspect; end
  end

  module Resource
    mixes_in_class_methods(::Oxcel::Resource::ClassMethods)

    STYLE_KEYS = T.let(T.unsafe(nil), T::Array[::Symbol])

    class ColumnDef < ::Struct
      sig { returns(::Symbol) }
      def name; end

      sig { returns(::String) }
      def header; end

      sig { returns(T.nilable(::Numeric)) }
      def width; end

      sig { returns(T.nilable(T::Hash[::Symbol, T.untyped])) }
      def style_options; end

      sig { returns(T.nilable(::Proc)) }
      def condition; end

      sig { returns(T.nilable(::Proc)) }
      def extractor; end
    end

    class Config
      sig { returns(T::Array[::Oxcel::Resource::ColumnDef]) }
      def columns; end

      sig { params(val: T::Array[::Oxcel::Resource::ColumnDef]).returns(T::Array[::Oxcel::Resource::ColumnDef]) }
      def columns=(val); end

      sig { returns(T.nilable(::String)) }
      def sheet_name; end

      sig { params(val: T.nilable(::String)).returns(T.nilable(::String)) }
      def sheet_name=(val); end

      sig { returns(T::Boolean) }
      def constant_memory; end

      sig { params(val: T::Boolean).returns(T::Boolean) }
      def constant_memory=(val); end

      sig { returns(T.nilable(T::Boolean)) }
      def escape_formulas; end

      sig { params(val: T.nilable(T::Boolean)).returns(T.nilable(T::Boolean)) }
      def escape_formulas=(val); end

      sig { returns(T::Boolean) }
      def freeze_header; end

      sig { params(val: T::Boolean).returns(T::Boolean) }
      def freeze_header=(val); end

      sig { returns(T::Boolean) }
      def autofilter; end

      sig { params(val: T::Boolean).returns(T::Boolean) }
      def autofilter=(val); end

      sig { returns(T::Boolean) }
      def include_header; end

      sig { params(val: T::Boolean).returns(T::Boolean) }
      def include_header=(val); end

      sig { returns(T.nilable(T::Hash[::Symbol, T.untyped])) }
      def header_style; end

      sig { params(val: T.nilable(T::Hash[::Symbol, T.untyped])).returns(T.nilable(T::Hash[::Symbol, T.untyped])) }
      def header_style=(val); end

      sig { returns(T.nilable(::Float)) }
      def header_height; end

      sig { params(val: T.nilable(::Float)).returns(T.nilable(::Float)) }
      def header_height=(val); end

      sig { returns(T.nilable(T::Hash[::Symbol, T.untyped])) }
      def page_setup; end

      sig { params(val: T.nilable(T::Hash[::Symbol, T.untyped])).returns(T.nilable(T::Hash[::Symbol, T.untyped])) }
      def page_setup=(val); end

      sig { returns(T.nilable(::String)) }
      def tab_color; end

      sig { params(val: T.nilable(::String)).returns(T.nilable(::String)) }
      def tab_color=(val); end

      sig { returns(T::Array[::Proc]) }
      def after_write_hooks; end

      sig { params(val: T::Array[::Proc]).returns(T::Array[::Proc]) }
      def after_write_hooks=(val); end

      sig { returns(::Oxcel::Resource::Config) }
      def deep_copy; end
    end

    module ClassMethods
      sig { returns(::Oxcel::Resource::Config) }
      def _oxcel_config; end

      sig { returns(T::Array[::Oxcel::Resource::ColumnDef]) }
      def _oxcel_columns; end

      sig { params(name: T.nilable(T.any(::String, ::Symbol))).returns(::String) }
      def sheet_name(name = T.unsafe(nil)); end

      sig { params(enabled: T.nilable(T::Boolean)).returns(T::Boolean) }
      def constant_memory(enabled = T.unsafe(nil)); end

      sig { params(enabled: T.nilable(T::Boolean)).returns(T.nilable(T::Boolean)) }
      def escape_formulas(enabled = T.unsafe(nil)); end

      sig { params(enabled: T.nilable(T::Boolean)).returns(T::Boolean) }
      def freeze_header(enabled = T.unsafe(nil)); end

      sig { params(enabled: T.nilable(T::Boolean)).returns(T::Boolean) }
      def autofilter(enabled = T.unsafe(nil)); end

      sig { params(enabled: T.nilable(T::Boolean)).returns(T::Boolean) }
      def include_header(enabled = T.unsafe(nil)); end

      sig { params(options: T.untyped).returns(T.nilable(T::Hash[::Symbol, T.untyped])) }
      def header_style(**options); end

      sig { params(height: T.nilable(::Numeric)).returns(T.nilable(::Float)) }
      def header_height(height = T.unsafe(nil)); end

      sig { params(options: T.untyped).returns(T.nilable(T::Hash[::Symbol, T.untyped])) }
      def page_setup(**options); end

      sig { params(hex: T.nilable(::String)).returns(T.nilable(::String)) }
      def tab_color(hex = T.unsafe(nil)); end

      sig do
        params(
          name: T.any(::Symbol, ::String),
          header: T.nilable(::String),
          width: T.nilable(::Numeric),
          style: T.nilable(T::Hash[::Symbol, T.untyped]),
          if: T.nilable(::Proc),
          inline_style: T.untyped,
          block: T.nilable(::Proc)
        ).void
      end
      def column(
        name,
        header: T.unsafe(nil),
        width: T.unsafe(nil),
        style: T.unsafe(nil),
        if: T.unsafe(nil),
        **inline_style,
        &block
      ); end

      sig { params(names: T.any(::Symbol, ::String), shared_options: T.untyped).void }
      def columns(*names, **shared_options); end

      sig { params(block: ::Proc).void }
      def after_write(&block); end
    end

    sig { returns(T::Enumerable[T.untyped]) }
    def records; end

    sig { returns(T::Hash[T.untyped, T.untyped]) }
    def params; end

    sig do
      params(
        records: T::Enumerable[T.untyped],
        params: T::Hash[T.untyped, T.untyped],
        sheet_name: T.nilable(T.any(::String, ::Symbol)),
        constant_memory: T.nilable(T::Boolean),
        escape_formulas: T.nilable(T::Boolean)
      ).void
    end
    def initialize(
      records,
      params: T.unsafe(nil),
      sheet_name: T.unsafe(nil),
      constant_memory: T.unsafe(nil),
      escape_formulas: T.unsafe(nil)
    ); end

    sig { params(workbook: ::Oxcel::Workbook).returns(::Oxcel::Sheet) }
    def write_to(workbook); end

    sig { params(path: T.any(::String, ::Pathname)).returns(T.any(::String, ::Pathname)) }
    def save(path); end

    sig { params(path: T.any(::String, ::Pathname)).returns(T.any(::String, ::Pathname)) }
    def to_file(path); end

    sig { returns(::String) }
    def to_bytes; end

    sig { returns(::String) }
    def inspect; end
  end

  class CellDiff
    sig { params(sheet: ::String, row: ::Integer, col: ::Integer, left: T.untyped, right: T.untyped).void }
    def initialize(sheet:, row:, col:, left:, right:); end

    sig { returns(::String) }
    def sheet; end

    sig { returns(::Integer) }
    def row; end

    sig { returns(::Integer) }
    def col; end

    sig { returns(T.untyped) }
    def left; end

    sig { returns(T.untyped) }
    def right; end

    sig { returns(::String) }
    def cell_ref; end

    sig { params(other: T.untyped).returns(T::Boolean) }
    def ==(other); end

    sig { params(other: T.untyped).returns(T::Boolean) }
    def eql?(other); end

    sig { returns(::Integer) }
    def hash; end

    sig { returns(T::Hash[::Symbol, T.untyped]) }
    def to_h; end

    sig { returns(::String) }
    def to_s; end

    sig { returns(::String) }
    def inspect; end
  end

  class DiffResult
    sig do
      params(
        left_sheets: T::Array[::String],
        right_sheets: T::Array[::String],
        differences: T::Array[::Oxcel::CellDiff],
        truncated: T::Boolean,
        sheet_names_matched: T.nilable(T::Boolean)
      ).void
    end
    def initialize(left_sheets:, right_sheets:, differences:, truncated: T.unsafe(nil), sheet_names_matched: T.unsafe(nil)); end

    sig { returns(T::Array[::String]) }
    def left_sheets; end

    sig { returns(T::Array[::String]) }
    def right_sheets; end

    sig { returns(T::Array[::Oxcel::CellDiff]) }
    def differences; end

    sig { returns(T::Boolean) }
    def truncated; end

    sig { returns(T::Boolean) }
    def sheet_names_match?; end

    sig { returns(T::Boolean) }
    def identical?; end

    sig { returns(T::Boolean) }
    def different?; end

    sig { returns(T::Boolean) }
    def truncated?; end

    sig { returns(::String) }
    def summary; end

    sig { returns(::String) }
    def to_s; end

    sig { returns(::String) }
    def inspect; end
  end

  module Diff
    sig do
      params(
        left: T.untyped,
        right: T.untyped,
        sheets: T.nilable(T.any(::String, ::Symbol, T::Array[T.any(::String, ::Symbol)])),
        format_left: FormatOption,
        format_right: FormatOption,
        tolerance: ::Numeric,
        ignore_trailing_nils: T::Boolean,
        coerce_integers: T::Boolean,
        max_diffs: T.nilable(::Integer)
      ).returns(::Oxcel::DiffResult)
    end
    def self.compare(
      left,
      right,
      sheets: T.unsafe(nil),
      format_left: T.unsafe(nil),
      format_right: T.unsafe(nil),
      tolerance: T.unsafe(nil),
      ignore_trailing_nils: T.unsafe(nil),
      coerce_integers: T.unsafe(nil),
      max_diffs: T.unsafe(nil)
    ); end

    sig { params(index: ::Integer).returns(::String) }
    def self.col_index_to_letters(index); end
  end

  module Rails
    MIME_TYPE = T.let(T.unsafe(nil), ::String)

    sig { void }
    def self.install!; end
  end

  module Compat
    module Roo
      class Cell
        sig { params(value: T.untyped, coordinate: T.nilable([::Integer, ::Integer])).void }
        def initialize(value, coordinate: T.unsafe(nil)); end

        sig { returns(T.untyped) }
        def value; end

        sig { returns(T.nilable([::Integer, ::Integer])) }
        def coordinate; end

        sig { returns(T::Boolean) }
        def empty?; end

        sig { returns(::String) }
        def to_s; end

        sig { params(other: T.untyped).returns(T::Boolean) }
        def ==(other); end
      end

      class Sheet
        sig { returns(::String) }
        def name; end

        sig { returns(T.nilable(::Integer)) }
        def first_row; end

        sig { returns(T.nilable(::Integer)) }
        def last_row; end

        sig { returns(T.nilable(::Integer)) }
        def first_column; end

        sig { returns(T.nilable(::Integer)) }
        def last_column; end

        sig { params(row_number: ::Integer).returns(T::Array[CellValue]) }
        def row(row_number); end

        sig { params(row_number: ::Integer, col: T.any(::Integer, ::String, ::Symbol)).returns(CellValue) }
        def cell(row_number, col); end

        sig do
          params(
            offset: ::Integer,
            max_rows: T.nilable(::Integer),
            pad_cells: T::Boolean,
            block: T.nilable(T.proc.params(row: T::Array[::Oxcel::Compat::Roo::Cell]).void)
          ).returns(T::Enumerator[T::Array[::Oxcel::Compat::Roo::Cell]])
        end
        def each_row_streaming(offset: T.unsafe(nil), max_rows: T.unsafe(nil), pad_cells: T.unsafe(nil), &block); end

        sig { params(options: T::Hash[T.untyped, T.untyped]).returns(T::Array[T.untyped]) }
        def parse(options = T.unsafe(nil)); end

        sig do
          params(
            headers: T.nilable(T::Hash[T.untyped, T.untyped]),
            block: T.nilable(T.proc.params(row: T.untyped).void)
          ).returns(T::Enumerator[T.untyped])
        end
        def each(headers = T.unsafe(nil), &block); end
      end

      class Excelx
        sig do
          params(
            path_or_io: T.untyped,
            file_warning: ::Symbol,
            extension: FormatOption,
            coerce_integers: T::Boolean,
            expand_merged: T::Boolean
          ).void
        end
        def initialize(
          path_or_io,
          file_warning: T.unsafe(nil),
          extension: T.unsafe(nil),
          coerce_integers: T.unsafe(nil),
          expand_merged: T.unsafe(nil)
        ); end

        sig { returns(T.nilable(::String)) }
        def default_sheet; end

        sig { params(name: T.any(::String, ::Symbol)).returns(::String) }
        def default_sheet=(name); end

        sig { returns(T::Array[::String]) }
        def sheets; end

        sig { params(index_or_name: T.any(::Integer, ::String, ::Symbol)).returns(::Oxcel::Compat::Roo::Sheet) }
        def sheet(index_or_name); end

        sig { returns(T.nilable(::Integer)) }
        def first_row; end

        sig { returns(T.nilable(::Integer)) }
        def last_row; end

        sig { returns(T.nilable(::Integer)) }
        def first_column; end

        sig { returns(T.nilable(::Integer)) }
        def last_column; end

        sig { params(row_number: ::Integer).returns(T::Array[CellValue]) }
        def row(row_number); end

        sig { params(row_number: ::Integer, col: T.any(::Integer, ::String, ::Symbol)).returns(CellValue) }
        def cell(row_number, col); end

        sig do
          params(
            offset: ::Integer,
            max_rows: T.nilable(::Integer),
            pad_cells: T::Boolean,
            block: T.nilable(T.proc.params(row: T::Array[::Oxcel::Compat::Roo::Cell]).void)
          ).returns(T::Enumerator[T::Array[::Oxcel::Compat::Roo::Cell]])
        end
        def each_row_streaming(offset: T.unsafe(nil), max_rows: T.unsafe(nil), pad_cells: T.unsafe(nil), &block); end

        sig { params(options: T::Hash[T.untyped, T.untyped]).returns(T::Array[T.untyped]) }
        def parse(options = T.unsafe(nil)); end

        sig do
          params(
            headers: T.nilable(T::Hash[T.untyped, T.untyped]),
            block: T.nilable(T.proc.params(row: T.untyped).void)
          ).returns(T::Enumerator[T.untyped])
        end
        def each(headers = T.unsafe(nil), &block); end

        sig { returns(NilClass) }
        def close; end
      end

      module Spreadsheet
        sig { params(path_or_io: T.untyped, options: T::Hash[T.untyped, T.untyped]).returns(::Oxcel::Compat::Roo::Excelx) }
        def self.open(path_or_io, options = T.unsafe(nil)); end
      end
    end

    module Caxlsx
      module A1Ref
        sig { params(ref: ::String).returns([::Integer, ::Integer]) }
        def self.parse_cell(ref); end

        sig { params(range_str: ::String).returns([::Integer, ::Integer, ::Integer, ::Integer]) }
        def self.parse_range(range_str); end

        sig { params(hex: T.nilable(::String)).returns(T.nilable(::String)) }
        def self.normalize_color(hex); end
      end

      class Styles
        sig { params(options: T.untyped).returns(::Oxcel::Style) }
        def add_style(**options); end
      end

      class Pane
        sig { returns(T.nilable(::Symbol)) }
        def state; end

        sig { params(val: T.nilable(::Symbol)).returns(T.nilable(::Symbol)) }
        def state=(val); end

        sig { returns(::Integer) }
        def x_split; end

        sig { params(val: ::Integer).returns(::Integer) }
        def x_split=(val); end

        sig { returns(::Integer) }
        def y_split; end

        sig { params(val: ::Integer).returns(::Integer) }
        def y_split=(val); end
      end

      class SheetView
        sig { params(block: T.nilable(T.proc.params(pane: ::Oxcel::Compat::Caxlsx::Pane).void)).returns(::Oxcel::Compat::Caxlsx::Pane) }
        def pane(&block); end
      end

      class Worksheet
        sig { returns(::String) }
        def name; end

        sig { returns(::Integer) }
        def row_count; end

        sig do
          params(
            values: T::Array[T.untyped],
            style: T.untyped,
            types: T.nilable(T.any(::Symbol, T::Array[T.nilable(::Symbol)])),
            height: T.nilable(::Numeric)
          ).returns(T.self_type)
        end
        def add_row(values = T.unsafe(nil), style: T.unsafe(nil), types: T.unsafe(nil), height: T.unsafe(nil)); end

        sig { params(widths: T.nilable(::Numeric)).returns(T.self_type) }
        def column_widths(*widths); end

        sig { params(range_str: ::String, text: T.untyped, style: StyleOption).returns(T.self_type) }
        def merge_cells(range_str, text = T.unsafe(nil), style: T.unsafe(nil)); end

        sig { params(range_str: ::String).returns(::String) }
        def auto_filter=(range_str); end

        sig { returns(::Oxcel::Compat::Caxlsx::SheetView) }
        def sheet_view; end

        sig do
          params(
            ref: ::String,
            text: ::String,
            author: T.nilable(::String),
            width: T.nilable(::Integer),
            height: T.nilable(::Integer)
          ).returns(T.self_type)
        end
        def add_comment(ref:, text:, author: T.unsafe(nil), width: T.unsafe(nil), height: T.unsafe(nil)); end

        sig { params(range_str: ::String, opts: T::Hash[::Symbol, T.untyped]).returns(T.self_type) }
        def add_data_validation(range_str, opts = T.unsafe(nil)); end
      end

      class Workbook
        sig { returns(T::Array[::Oxcel::Compat::Caxlsx::Worksheet]) }
        def worksheets; end

        sig do
          params(
            block: T.nilable(T.proc.params(styles: ::Oxcel::Compat::Caxlsx::Styles).void)
          ).returns(::Oxcel::Compat::Caxlsx::Styles)
        end
        def styles(&block); end

        sig do
          params(
            name: T.any(::String, ::Symbol),
            constant_memory: T::Boolean,
            block: T.nilable(T.proc.params(sheet: ::Oxcel::Compat::Caxlsx::Worksheet).void)
          ).returns(::Oxcel::Compat::Caxlsx::Worksheet)
        end
        def add_worksheet(name: T.unsafe(nil), constant_memory: T.unsafe(nil), &block); end
      end

      class Package
        sig { params(constant_memory: T::Boolean, escape_formulas: T.nilable(T::Boolean)).void }
        def initialize(constant_memory: T.unsafe(nil), escape_formulas: T.unsafe(nil)); end

        sig { returns(T::Boolean) }
        def use_shared_strings; end

        sig { params(val: T::Boolean).returns(T::Boolean) }
        def use_shared_strings=(val); end

        sig { returns(T::Boolean) }
        def use_autowidth; end

        sig { params(val: T::Boolean).returns(T::Boolean) }
        def use_autowidth=(val); end

        sig { returns(::Oxcel::Compat::Caxlsx::Workbook) }
        def workbook; end

        sig { params(path: T.any(::String, ::Pathname)).returns(T::Boolean) }
        def serialize(path); end

        sig { returns(::StringIO) }
        def to_stream; end
      end
    end
  end

  class << self
    sig { returns(::Oxcel::Configuration) }
    def config; end

    sig { returns(::Oxcel::Configuration) }
    def configuration; end

    sig do
      params(
        block: T.nilable(T.proc.params(config: ::Oxcel::Configuration).void)
      ).returns(::Oxcel::Configuration)
    end
    def configure(&block); end

    sig { returns(::Oxcel::Configuration) }
    def reset_config!; end

    sig { returns(::Oxcel::Configuration) }
    def reset_configuration!; end

    sig do
      params(
        path_or_io: T.untyped,
        format: FormatOption,
        block: T.nilable(T.proc.params(reader: ::Oxcel::Reader).returns(T.untyped))
      ).returns(T.untyped)
    end
    def open(path_or_io, format: T.unsafe(nil), &block); end

    sig do
      params(
        bytes: ::String,
        format: FormatOption,
        block: T.nilable(T.proc.params(reader: ::Oxcel::Reader).returns(T.untyped))
      ).returns(T.untyped)
    end
    def open_bytes(bytes, format: T.unsafe(nil), &block); end

    sig { params(path_or_io: T.untyped, format: FormatOption).returns(T::Array[::String]) }
    def sheet_names(path_or_io, format: T.unsafe(nil)); end

    sig do
      params(
        path_or_io: T.untyped,
        sheet: SheetSelector,
        format: FormatOption,
        coerce_integers: T.nilable(T::Boolean),
        expand_merged: T::Boolean
      ).returns(T::Array[T::Array[CellValue]])
    end
    def read(
      path_or_io,
      sheet: T.unsafe(nil),
      format: T.unsafe(nil),
      coerce_integers: T.unsafe(nil),
      expand_merged: T.unsafe(nil)
    ); end

    sig do
      params(
        path_or_io: T.untyped,
        sheet: SheetSelector,
        format: FormatOption,
        coerce_integers: T.nilable(T::Boolean),
        skip_empty: T::Boolean,
        expand_merged: T::Boolean,
        block: T.nilable(T.proc.params(row: T::Array[CellValue]).void)
      ).returns(T::Enumerator[T::Array[CellValue]])
    end
    def each_row(
      path_or_io,
      sheet: T.unsafe(nil),
      format: T.unsafe(nil),
      coerce_integers: T.unsafe(nil),
      skip_empty: T.unsafe(nil),
      expand_merged: T.unsafe(nil),
      &block
    ); end

    sig do
      params(
        path_or_io: T.untyped,
        sheet: SheetSelector,
        format: FormatOption,
        headers: T.nilable(T::Array[T.untyped]),
        coerce_integers: T.nilable(T::Boolean),
        symbolize_keys: T::Boolean,
        skip_empty: T::Boolean,
        expand_merged: T::Boolean,
        block: T.nilable(T.proc.params(row: T::Hash[T.any(::String, ::Symbol), CellValue]).void)
      ).returns(T::Enumerator[T::Hash[T.any(::String, ::Symbol), CellValue]])
    end
    def each_hash(
      path_or_io,
      sheet: T.unsafe(nil),
      format: T.unsafe(nil),
      headers: T.unsafe(nil),
      coerce_integers: T.unsafe(nil),
      symbolize_keys: T.unsafe(nil),
      skip_empty: T.unsafe(nil),
      expand_merged: T.unsafe(nil),
      &block
    ); end

    sig do
      params(
        path: T.any(::String, ::Pathname),
        constant_memory: T.nilable(T::Boolean),
        escape_formulas: T.nilable(T::Boolean),
        block: T.nilable(T.proc.params(workbook: ::Oxcel::Workbook).void)
      ).returns(T.any(::String, ::Pathname))
    end
    def write(path, constant_memory: T.unsafe(nil), escape_formulas: T.unsafe(nil), &block); end

    sig do
      params(
        constant_memory: T.nilable(T::Boolean),
        escape_formulas: T.nilable(T::Boolean),
        block: T.nilable(T.proc.params(workbook: ::Oxcel::Workbook).void)
      ).returns(::String)
    end
    def to_bytes(constant_memory: T.unsafe(nil), escape_formulas: T.unsafe(nil), &block); end

    sig { params(expression: T.untyped).returns(::Oxcel::Formula) }
    def formula(expression); end

    sig { params(url: T.untyped, text: T.untyped).returns(::Oxcel::Hyperlink) }
    def link(url, text = T.unsafe(nil)); end

    sig { params(value: T.untyped, style: T.nilable(::Oxcel::Style)).returns(::Oxcel::Cell) }
    def cell(value, style: T.unsafe(nil)); end

    sig do
      params(
        left: T.untyped,
        right: T.untyped,
        sheets: T.nilable(T.any(::String, ::Symbol, T::Array[T.any(::String, ::Symbol)])),
        format_left: FormatOption,
        format_right: FormatOption,
        tolerance: ::Numeric,
        ignore_trailing_nils: T::Boolean,
        coerce_integers: T::Boolean,
        max_diffs: T.nilable(::Integer)
      ).returns(::Oxcel::DiffResult)
    end
    def diff(
      left,
      right,
      sheets: T.unsafe(nil),
      format_left: T.unsafe(nil),
      format_right: T.unsafe(nil),
      tolerance: T.unsafe(nil),
      ignore_trailing_nils: T.unsafe(nil),
      coerce_integers: T.unsafe(nil),
      max_diffs: T.unsafe(nil)
    ); end
  end
end
