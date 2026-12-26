# typed: true

# Hand-authored Sorbet / Tapioca type definitions exported by the `oxcel` gem.
# Tapioca automatically imports `rbi/**/*.rbi` when running `bin/tapioca gem oxcel`.

module Oxcel
  VERSION = T.let(T.unsafe(nil), ::String)

  CellValue = T.type_alias { T.nilable(T.any(::String, ::Integer, ::Float, T::Boolean, ::Date, ::Time, ::Oxcel::TimeOfDay, ::Oxcel::Duration, ::Oxcel::ErrorValue)) }
  SheetSelector = T.type_alias { T.nilable(T.any(::String, ::Symbol, ::Integer)) }
  FormatOption = T.type_alias { T.nilable(T.any(::String, ::Symbol)) }
  StyleOption = T.type_alias { T.nilable(T.any(::Oxcel::Style, T::Hash[T.any(::Symbol, ::String), T.untyped])) }
  PathLike = T.type_alias { T.any(::String, ::Pathname, ::File, ::Tempfile) }

  class Error < ::StandardError; end
  class FileError < ::Oxcel::Error; end
  class ClosedWorkbookError < ::Oxcel::Error; end
  class DataLossError < ::Oxcel::Error; end
  class DuplicateHeaderError < ::Oxcel::Error; end
  class SheetNotFoundError < ::Oxcel::Error; end
  class RowLimitError < ::Oxcel::Error; end

  class Configuration
    LARGE_INTEGER_POLICIES = T.let(T.unsafe(nil), T::Array[::Symbol])
    TRUNCATE_POLICIES = T.let(T.unsafe(nil), T::Array[::Symbol])
    DUPLICATE_HEADER_POLICIES = T.let(T.unsafe(nil), T::Array[::Symbol])
    DEFAULT_MAX_UNCOMPRESSED_SIZE = T.let(T.unsafe(nil), ::Integer)

    sig { params(val: ::Integer).returns(::Integer) }
    def self.normalize_max_uncompressed_size(val); end

    sig { params(val: T.any(::Symbol, ::String)).returns(::Symbol) }
    def self.normalize_large_integers(val); end

    sig { params(val: T.any(::Symbol, ::String)).returns(::Symbol) }
    def self.normalize_on_truncate(val); end

    sig { params(val: T.any(::Symbol, ::String)).returns(::Symbol) }
    def self.normalize_duplicate_headers(val); end

    sig { params(val: T.any(::Symbol, ::String)).returns(::Symbol) }
    def self.normalize_locale(val); end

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

    sig { returns(T::Boolean) }
    def strict_sheet; end

    sig { params(val: T::Boolean).returns(T::Boolean) }
    def strict_sheet=(val); end

    sig { returns(::Symbol) }
    def large_integers; end

    sig { params(val: T.any(::Symbol, ::String)).returns(::Symbol) }
    def large_integers=(val); end

    sig { returns(::Symbol) }
    def on_truncate; end

    sig { params(val: T.any(::Symbol, ::String)).returns(::Symbol) }
    def on_truncate=(val); end

    sig { returns(::Symbol) }
    def duplicate_headers; end

    sig { params(val: T.any(::Symbol, ::String)).returns(::Symbol) }
    def duplicate_headers=(val); end

    sig { returns(::Symbol) }
    def locale; end

    sig { params(val: T.any(::Symbol, ::String)).returns(::Symbol) }
    def locale=(val); end

    sig { returns(::Integer) }
    def max_uncompressed_size; end

    sig { params(val: ::Integer).returns(::Integer) }
    def max_uncompressed_size=(val); end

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

    sig { returns(T.nilable(::Integer)) }
    def _oxcel_cell_workbook_id; end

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

  class ErrorValue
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

  class RichText
    sig { params(segments: T::Array[T.untyped]).void }
    def initialize(segments); end

    sig { returns(T::Array[[::String, T.nilable(::Oxcel::Style)]]) }
    def segments; end

    sig { returns(T::Array[[::String, T.nilable(::Integer), T.nilable(::Integer)]]) }
    def _oxcel_rich_segments; end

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

  class TimeOfDay
    include ::Comparable

    sig { params(hour: ::Integer, min: ::Integer, sec: ::Integer, usec: ::Integer).void }
    def initialize(hour, min = T.unsafe(nil), sec = T.unsafe(nil), usec = T.unsafe(nil)); end

    sig { returns(::Integer) }
    def hour; end

    sig { returns(::Integer) }
    def min; end

    sig { returns(::Integer) }
    def minute; end

    sig { returns(::Integer) }
    def sec; end

    sig { returns(::Integer) }
    def second; end

    sig { returns(::Integer) }
    def usec; end

    sig { returns(::Float) }
    def total_seconds; end

    sig { returns(::Float) }
    def to_f; end

    sig { returns(::Integer) }
    def to_i; end

    sig { returns(::Float) }
    def to_serial; end

    sig { returns(::Float) }
    def _oxcel_time_serial; end

    sig { params(fmt: ::String).returns(::String) }
    def strftime(fmt); end

    sig { returns(::String) }
    def to_s; end

    sig { params(other: T.untyped).returns(T.nilable(::Integer)) }
    def <=>(other); end

    sig { params(other: T.untyped).returns(T::Boolean) }
    def ==(other); end

    sig { params(other: T.untyped).returns(T::Boolean) }
    def eql?(other); end

    sig { returns(::Integer) }
    def hash; end

    sig { returns(::String) }
    def inspect; end
  end

  class Duration
    include ::Comparable

    sig { params(total_usec: ::Integer).returns(::Oxcel::Duration) }
    def self.from_microseconds(total_usec); end

    sig do
      params(
        hours: ::Integer,
        min: ::Integer,
        sec: ::Integer,
        usec: ::Integer,
        seconds: T.nilable(::Numeric)
      ).void
    end
    def initialize(
      hours: T.unsafe(nil),
      min: T.unsafe(nil),
      sec: T.unsafe(nil),
      usec: T.unsafe(nil),
      seconds: T.unsafe(nil)
    ); end

    sig { returns(::Integer) }
    def total_usec; end

    sig { returns(T::Boolean) }
    def negative?; end

    sig { returns(::Integer) }
    def hours; end

    sig { returns(::Integer) }
    def min; end

    sig { returns(::Integer) }
    def minutes; end

    sig { returns(::Integer) }
    def sec; end

    sig { returns(::Integer) }
    def seconds; end

    sig { returns(::Integer) }
    def usec; end

    sig { returns(::Float) }
    def total_seconds; end

    sig { returns(::Float) }
    def to_f; end

    sig { returns(::Integer) }
    def to_i; end

    sig { returns(::Float) }
    def to_serial; end

    sig { returns(::Float) }
    def _oxcel_duration_serial; end

    sig { returns(::String) }
    def to_s; end

    sig { params(other: T.untyped).returns(T.nilable(::Integer)) }
    def <=>(other); end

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

    Elem = type_member { { fixed: T::Array[::Oxcel::CellValue] } }

    sig do
      params(
        bytes: ::String,
        format: ::Oxcel::FormatOption,
        password: T.nilable(::String),
        max_uncompressed_size: T.nilable(::Integer)
      ).returns(::Oxcel::Reader)
    end
    def self.from_bytes(bytes, format: T.unsafe(nil), password: T.unsafe(nil), max_uncompressed_size: T.unsafe(nil)); end

    sig do
      params(
        path_or_io: T.untyped,
        format: ::Oxcel::FormatOption,
        password: T.nilable(::String),
        max_uncompressed_size: T.nilable(::Integer)
      ).void
    end
    def initialize(path_or_io, format: T.unsafe(nil), password: T.unsafe(nil), max_uncompressed_size: T.unsafe(nil)); end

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

    sig { params(sheet: ::Oxcel::SheetSelector).returns([::Integer, ::Integer]) }
    def dimensions(sheet = T.unsafe(nil)); end

    sig { params(sheet: ::Oxcel::SheetSelector).returns(T::Array[[::Integer, ::Integer, ::Integer, ::Integer]]) }
    def merged_regions(sheet = T.unsafe(nil)); end

    sig { params(sheet: ::Oxcel::SheetSelector).returns(T::Hash[[::Integer, ::Integer], ::String]) }
    def formulas(sheet = T.unsafe(nil)); end

    sig { params(sheet: ::Oxcel::SheetSelector).returns(T::Hash[::Integer, ::String]) }
    def column_formats(sheet = T.unsafe(nil)); end

    sig { params(sheet: ::Oxcel::SheetSelector).returns(T::Hash[[::Integer, ::Integer], ::String]) }
    def cell_formats(sheet = T.unsafe(nil)); end

    sig do
      params(
        sheet: ::Oxcel::SheetSelector,
        coerce_integers: T.nilable(T::Boolean),
        expand_merged: T::Boolean
      ).returns(T::Array[T::Array[::Oxcel::CellValue]])
    end
    def read(sheet = T.unsafe(nil), coerce_integers: T.unsafe(nil), expand_merged: T.unsafe(nil)); end

    sig do
      params(
        sheet: ::Oxcel::SheetSelector,
        coerce_integers: T.nilable(T::Boolean),
        skip_empty: T::Boolean,
        expand_merged: T::Boolean,
        preserve_leading_empty: T::Boolean,
        pad_to: T.nilable(::Integer),
        max_rows: T.nilable(::Integer),
        block: T.nilable(T.proc.params(row: T::Array[::Oxcel::CellValue]).void)
      ).returns(T.nilable(T::Enumerator[T::Array[::Oxcel::CellValue]]))
    end
    def each_row(
      sheet = T.unsafe(nil),
      coerce_integers: T.unsafe(nil),
      skip_empty: T.unsafe(nil),
      expand_merged: T.unsafe(nil),
      preserve_leading_empty: T.unsafe(nil),
      pad_to: T.unsafe(nil),
      max_rows: T.unsafe(nil),
      &block
    ); end

    sig do
      params(
        sheet: ::Oxcel::SheetSelector,
        coerce_integers: T.nilable(T::Boolean),
        skip_empty: T::Boolean,
        expand_merged: T::Boolean,
        preserve_leading_empty: T::Boolean,
        pad_to: T.nilable(::Integer),
        max_rows: T.nilable(::Integer),
        block: T.nilable(T.proc.params(row: T::Array[::Oxcel::CellValue]).void)
      ).returns(T.nilable(T::Enumerator[T::Array[::Oxcel::CellValue]]))
    end
    def each(
      sheet = T.unsafe(nil),
      coerce_integers: T.unsafe(nil),
      skip_empty: T.unsafe(nil),
      expand_merged: T.unsafe(nil),
      preserve_leading_empty: T.unsafe(nil),
      pad_to: T.unsafe(nil),
      max_rows: T.unsafe(nil),
      &block
    ); end

    sig do
      params(
        sheet: ::Oxcel::SheetSelector,
        io: T.untyped,
        coerce_integers: T.nilable(T::Boolean),
        skip_empty: T::Boolean,
        expand_merged: T::Boolean,
        preserve_leading_empty: T::Boolean,
        pad_to: T.nilable(T.any(::Integer, ::Symbol)),
        separator: ::String,
        time_format: T.nilable(T.any(::Symbol, ::String)),
        format_cell: T.untyped
      ).returns(T.untyped)
    end
    def to_csv(
      sheet = T.unsafe(nil),
      io: T.unsafe(nil),
      coerce_integers: T.unsafe(nil),
      skip_empty: T.unsafe(nil),
      expand_merged: T.unsafe(nil),
      preserve_leading_empty: T.unsafe(nil),
      pad_to: T.unsafe(nil),
      separator: T.unsafe(nil),
      time_format: T.unsafe(nil),
      format_cell: T.unsafe(nil)
    ); end

    sig do
      params(
        sheet: ::Oxcel::SheetSelector,
        headers: T.nilable(T::Array[T.untyped]),
        coerce_integers: T.nilable(T::Boolean),
        symbolize_keys: T::Boolean,
        skip_empty: T::Boolean,
        expand_merged: T::Boolean,
        duplicate_headers: T.nilable(T.any(::Symbol, ::String)),
        strict: T::Boolean,
        max_rows: T.nilable(::Integer),
        block: T.nilable(T.proc.params(row: T::Hash[T.any(::String, ::Symbol), ::Oxcel::CellValue]).void)
      ).returns(T.nilable(T::Enumerator[T::Hash[T.any(::String, ::Symbol), ::Oxcel::CellValue]]))
    end
    def each_hash(
      sheet = T.unsafe(nil),
      headers: T.unsafe(nil),
      coerce_integers: T.unsafe(nil),
      symbolize_keys: T.unsafe(nil),
      skip_empty: T.unsafe(nil),
      expand_merged: T.unsafe(nil),
      duplicate_headers: T.unsafe(nil),
      strict: T.unsafe(nil),
      max_rows: T.unsafe(nil),
      &block
    ); end

    sig { returns(::String) }
    def inspect; end
  end

  class Sheet
    BATCH_SIZE = T.let(T.unsafe(nil), ::Integer)
    VALID_CELL_TYPES = T.let(T.unsafe(nil), T::Array[::Symbol])

    sig { params(native: T.untyped, index: ::Integer, name: ::String, workbook: ::Oxcel::Workbook).void }
    def initialize(native, index, name, workbook); end

    sig { returns(::String) }
    def name; end

    sig { returns(::Integer) }
    def row_count; end

    sig do
      params(
        values: T::Array[T.untyped],
        style: ::Oxcel::StyleOption,
        styles: T.nilable(T::Array[T.untyped]),
        types: T.nilable(T.any(::Symbol, T::Array[T.nilable(::Symbol)]))
      ).returns(T.self_type)
    end
    def add_row(values, style: T.unsafe(nil), styles: T.unsafe(nil), types: T.unsafe(nil)); end

    sig do
      params(
        values: T::Array[T.untyped],
        style: ::Oxcel::StyleOption,
        styles: T.nilable(T::Array[T.untyped]),
        types: T.nilable(T.any(::Symbol, T::Array[T.nilable(::Symbol)]))
      ).returns(T.self_type)
    end
    def <<(values, style: T.unsafe(nil), styles: T.unsafe(nil), types: T.unsafe(nil)); end

    sig do
      params(
        enum: T::Enumerable[T.untyped],
        style: ::Oxcel::StyleOption,
        styles: T.nilable(T::Array[T.untyped]),
        types: T.nilable(T.any(::Symbol, T::Array[T.nilable(::Symbol)]))
      ).returns(T.self_type)
    end
    def add_rows(enum, style: T.unsafe(nil), styles: T.unsafe(nil), types: T.unsafe(nil)); end

    sig do
      params(
        enum: T::Enumerable[T.untyped],
        style: ::Oxcel::StyleOption,
        styles: T.nilable(T::Array[T.untyped]),
        types: T.nilable(T.any(::Symbol, T::Array[T.nilable(::Symbol)])),
        block: T.nilable(T.proc.params(item: T.untyped).returns(T::Array[T.untyped]))
      ).returns(T.self_type)
    end
    def stream(enum, style: T.unsafe(nil), styles: T.unsafe(nil), types: T.unsafe(nil), &block); end

    sig { params(row: ::Integer, col: ::Integer, value: T.untyped, style: ::Oxcel::StyleOption).returns(T.self_type) }
    def write_cell(row, col, value, style: T.unsafe(nil)); end

    sig do
      params(
        first_row: ::Integer,
        first_col: ::Integer,
        last_row: ::Integer,
        last_col: ::Integer,
        text: T.untyped,
        style: ::Oxcel::StyleOption
      ).returns(T.self_type)
    end
    def merge_range(first_row, first_col, last_row, last_col, text = T.unsafe(nil), style: T.unsafe(nil)); end

    sig { params(first_row: ::Integer, first_col: ::Integer, last_row: ::Integer, last_col: ::Integer).returns(T.self_type) }
    def autofilter(first_row, first_col, last_row, last_col); end

    sig { params(col: ::Integer, width: ::Numeric).returns(T.self_type) }
    def column_width(col, width); end

    sig { params(col: ::Integer, style: ::Oxcel::StyleOption).returns(T.self_type) }
    def column_style(col, style); end

    sig { params(widths: T.nilable(::Numeric)).returns(T.self_type) }
    def column_widths(*widths); end

    sig { params(row: ::Integer, height: ::Numeric).returns(T.self_type) }
    def row_height(row, height); end

    sig { params(row: ::Integer, col: ::Integer).returns(T.self_type) }
    def freeze_panes(row, col = T.unsafe(nil)); end

    sig do
      params(
        cjk: T::Boolean,
        min_width: T.nilable(::Numeric),
        max_width: T.nilable(::Numeric)
      ).returns(T.self_type)
    end
    def autofit(cjk: T.unsafe(nil), min_width: T.unsafe(nil), max_width: T.unsafe(nil)); end

    sig do
      params(
        row: ::Integer,
        col: ::Integer,
        path_or_bytes: T.untyped,
        bytes: T.nilable(T::Boolean),
        scale_width: T.nilable(::Numeric),
        scale_height: T.nilable(::Numeric),
        alt_text: T.nilable(::String),
        fit_to_cell: T::Boolean
      ).returns(T.self_type)
    end
    def add_image(
      row,
      col,
      path_or_bytes,
      bytes: T.unsafe(nil),
      scale_width: T.unsafe(nil),
      scale_height: T.unsafe(nil),
      alt_text: T.unsafe(nil),
      fit_to_cell: T.unsafe(nil)
    ); end

    sig do
      params(
        first_row: ::Integer,
        first_col: ::Integer,
        last_row: ::Integer,
        last_col: ::Integer,
        name: T.nilable(::String),
        headers: T.nilable(T::Array[T.untyped]),
        style: T.nilable(T.any(::String, ::Symbol)),
        total_row: T.nilable(T::Boolean),
        banded_rows: T.nilable(T::Boolean),
        autofilter: T.nilable(T::Boolean),
        header_row: T.nilable(T::Boolean)
      ).returns(T.self_type)
    end
    def add_table(
      first_row,
      first_col,
      last_row,
      last_col,
      name: T.unsafe(nil),
      headers: T.unsafe(nil),
      style: T.unsafe(nil),
      total_row: T.unsafe(nil),
      banded_rows: T.unsafe(nil),
      autofilter: T.unsafe(nil),
      header_row: T.unsafe(nil)
    ); end

    sig do
      params(
        row: ::Integer,
        col: ::Integer,
        type: T.any(::String, ::Symbol),
        series: T::Array[T::Hash[T.untyped, T.untyped]],
        title: T.nilable(::String),
        width: T.nilable(::Integer),
        height: T.nilable(::Integer)
      ).returns(T.self_type)
    end
    def add_chart(
      row,
      col,
      type:,
      series:,
      title: T.unsafe(nil),
      width: T.unsafe(nil),
      height: T.unsafe(nil)
    ); end

    sig do
      params(
        first_row: ::Integer,
        first_col: ::Integer,
        last_row: ::Integer,
        last_col: ::Integer,
        type: T.any(::String, ::Symbol),
        criteria: T.nilable(T.any(::String, ::Symbol)),
        value: T.untyped,
        min_value: T.nilable(::Numeric),
        max_value: T.nilable(::Numeric),
        formula: T.nilable(::String),
        style: ::Oxcel::StyleOption,
        bar_color: T.nilable(::String),
        min_color: T.nilable(::String),
        mid_color: T.nilable(::String),
        max_color: T.nilable(::String)
      ).returns(T.self_type)
    end
    def add_conditional_format(
      first_row,
      first_col,
      last_row,
      last_col,
      type:,
      criteria: T.unsafe(nil),
      value: T.unsafe(nil),
      min_value: T.unsafe(nil),
      max_value: T.unsafe(nil),
      formula: T.unsafe(nil),
      style: T.unsafe(nil),
      bar_color: T.unsafe(nil),
      min_color: T.unsafe(nil),
      mid_color: T.unsafe(nil),
      max_color: T.unsafe(nil)
    ); end

    sig { params(hex: ::String).returns(T.self_type) }
    def tab_color(hex); end

    sig { params(visible: T::Boolean).returns(T.self_type) }
    def gridlines(visible); end

    sig { params(flag: T::Boolean).returns(T.self_type) }
    def hidden(flag = T.unsafe(nil)); end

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
        escape_formulas: T.nilable(T::Boolean),
        large_integers: T.nilable(T.any(::Symbol, ::String)),
        on_truncate: T.nilable(T.any(::Symbol, ::String)),
        strict: T::Boolean
      ).void
    end
    def initialize(
      constant_memory: T.unsafe(nil),
      default_date_format: T.unsafe(nil),
      default_datetime_format: T.unsafe(nil),
      escape_formulas: T.unsafe(nil),
      large_integers: T.unsafe(nil),
      on_truncate: T.unsafe(nil),
      strict: T.unsafe(nil)
    ); end

    sig { returns(T::Boolean) }
    def closed?; end

    sig { params(options: T.untyped).returns(::Oxcel::Style) }
    def add_style(**options); end

    sig do
      type_parameters(:U)
        .params(
          enabled: T.nilable(T::Boolean),
          block: T.proc.returns(T.type_parameter(:U))
        ).returns(T.type_parameter(:U))
    end
    def with_escape_formulas(enabled, &block); end

    sig do
      type_parameters(:U)
        .params(
          escape_formulas: T.nilable(T::Boolean),
          large_integers: T.nilable(T.any(::Symbol, ::String)),
          on_truncate: T.nilable(T.any(::Symbol, ::String)),
          block: T.proc.returns(T.type_parameter(:U))
        ).returns(T.type_parameter(:U))
    end
    def with_write_policies(escape_formulas: T.unsafe(nil), large_integers: T.unsafe(nil), on_truncate: T.unsafe(nil), &block); end

    sig do
      params(
        name: T.nilable(T.any(::String, ::Symbol)),
        constant_memory: T::Boolean,
        hidden: T::Boolean,
        block: T.nilable(T.proc.params(sheet: ::Oxcel::Sheet).void)
      ).returns(::Oxcel::Sheet)
    end
    def add_sheet(name = T.unsafe(nil), constant_memory: T.unsafe(nil), hidden: T.unsafe(nil), &block); end

    sig { params(path: ::Oxcel::PathLike).void }
    def save(path); end

    sig { returns(::String) }
    def to_bytes; end

    sig { returns(::String) }
    def inspect; end
  end

  module Exporter
    mixes_in_class_methods(::Oxcel::Exporter::ClassMethods)

    MAX_SHEET_NAME_LENGTH = T.let(T.unsafe(nil), ::Integer)
    MAX_ROW_HEIGHT = T.let(T.unsafe(nil), ::Float)
    STYLE_KEYS = T.let(T.unsafe(nil), T::Array[::Symbol])

    class Column < ::Struct
      extend T::Generic

      Elem = type_member { { fixed: T.untyped } }

      sig { returns(::Symbol) }
      def name; end

      sig { params(val: ::Symbol).returns(::Symbol) }
      def name=(val); end

      sig { returns(::String) }
      def header; end

      sig { params(val: ::String).returns(::String) }
      def header=(val); end

      sig { returns(T.nilable(::Numeric)) }
      def width; end

      sig { params(val: T.nilable(::Numeric)).returns(T.nilable(::Numeric)) }
      def width=(val); end

      sig { returns(T.nilable(T::Hash[::Symbol, T.untyped])) }
      def style_options; end

      sig { params(val: T.nilable(T::Hash[::Symbol, T.untyped])).returns(T.nilable(T::Hash[::Symbol, T.untyped])) }
      def style_options=(val); end

      sig { returns(T.untyped) }
      def condition; end

      sig { params(val: T.untyped).returns(T.untyped) }
      def condition=(val); end

      sig { returns(T.nilable(::Proc)) }
      def extractor; end

      sig { params(val: T.nilable(::Proc)).returns(T.nilable(::Proc)) }
      def extractor=(val); end
    end

    class Config
      sig { returns(T::Array[::Oxcel::Exporter::Column]) }
      def columns; end

      sig { params(val: T::Array[::Oxcel::Exporter::Column]).returns(T::Array[::Oxcel::Exporter::Column]) }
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
      def fast_pluck; end

      sig { params(val: T::Boolean).returns(T::Boolean) }
      def fast_pluck=(val); end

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

      sig { returns(T.nilable(::Symbol)) }
      def large_integers; end

      sig { params(val: T.nilable(::Symbol)).returns(T.nilable(::Symbol)) }
      def large_integers=(val); end

      sig { returns(T.nilable(::Symbol)) }
      def on_truncate; end

      sig { params(val: T.nilable(::Symbol)).returns(T.nilable(::Symbol)) }
      def on_truncate=(val); end

      sig { returns(T::Boolean) }
      def strict; end

      sig { params(val: T::Boolean).returns(T::Boolean) }
      def strict=(val); end

      sig { returns(T.nilable(::Symbol)) }
      def locale; end

      sig { params(val: T.nilable(::Symbol)).returns(T.nilable(::Symbol)) }
      def locale=(val); end

      sig { returns(::Oxcel::Exporter::Config) }
      def deep_copy; end
    end

    module ClassMethods
      sig { returns(::Oxcel::Exporter::Config) }
      def _oxcel_exporter_config; end

      sig { returns(T::Array[::Oxcel::Exporter::Column]) }
      def _oxcel_exporter_columns; end

      sig { params(name: T.nilable(T.any(::String, ::Symbol))).returns(::String) }
      def sheet_name(name = T.unsafe(nil)); end

      sig { params(enabled: T.nilable(T::Boolean)).returns(T::Boolean) }
      def constant_memory(enabled = T.unsafe(nil)); end

      sig { params(enabled: T.nilable(T::Boolean)).returns(T.nilable(T::Boolean)) }
      def escape_formulas(enabled = T.unsafe(nil)); end

      sig { params(policy: T.nilable(T.any(::Symbol, ::String))).returns(T.nilable(::Symbol)) }
      def large_integers(policy = T.unsafe(nil)); end

      sig { params(policy: T.nilable(T.any(::Symbol, ::String))).returns(T.nilable(::Symbol)) }
      def on_truncate(policy = T.unsafe(nil)); end

      sig { params(enabled: T.nilable(T::Boolean)).returns(T::Boolean) }
      def strict(enabled = T.unsafe(nil)); end

      sig { params(enabled: T.nilable(T::Boolean)).returns(T::Boolean) }
      def fast_pluck(enabled = T.unsafe(nil)); end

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
          style: T.nilable(T::Hash[T.any(::Symbol, ::String), T.untyped]),
          if: T.untyped,
          inline_style: T.untyped,
          block: T.untyped
        ).returns(::Oxcel::Exporter::Column)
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

      sig { params(names: T.any(::Symbol, ::String), shared_options: T.untyped, block: T.untyped).returns(T::Array[T.any(::Symbol, ::String)]) }
      def columns(*names, **shared_options, &block); end

      sig { params(block: T.untyped).void }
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
        escape_formulas: T.nilable(T::Boolean),
        fast_pluck: T.nilable(T::Boolean),
        large_integers: T.nilable(T.any(::Symbol, ::String)),
        on_truncate: T.nilable(T.any(::Symbol, ::String)),
        strict: T.nilable(T::Boolean)
      ).void
    end
    def initialize(
      records,
      params: T.unsafe(nil),
      sheet_name: T.unsafe(nil),
      constant_memory: T.unsafe(nil),
      escape_formulas: T.unsafe(nil),
      fast_pluck: T.unsafe(nil),
      large_integers: T.unsafe(nil),
      on_truncate: T.unsafe(nil),
      strict: T.unsafe(nil)
    ); end

    sig { params(workbook: ::Oxcel::Workbook).returns(::Oxcel::Sheet) }
    def write_to(workbook); end

    sig { params(path: ::Oxcel::PathLike).returns(::Oxcel::PathLike) }
    def save(path); end

    sig { params(path: ::Oxcel::PathLike).returns(::Oxcel::PathLike) }
    def to_file(path); end

    sig { returns(::String) }
    def to_bytes; end

    sig { returns(::String) }
    def inspect; end
  end

  module Diff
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

      sig do
        params(
          path: T.nilable(::Oxcel::PathLike),
          summary_sheet: ::String,
          escape_formulas: T::Boolean
        ).returns(T.any(::String, ::Oxcel::PathLike))
      end
      def to_xlsx(path = T.unsafe(nil), summary_sheet: T.unsafe(nil), escape_formulas: T.unsafe(nil)); end

      sig { params(summary_sheet: ::String, escape_formulas: T::Boolean).returns(::String) }
      def to_xlsx_bytes(summary_sheet: T.unsafe(nil), escape_formulas: T.unsafe(nil)); end
    end

    class Result
      sig do
        params(
          left_sheets: T::Array[::String],
          right_sheets: T::Array[::String],
          differences: T::Array[::Oxcel::Diff::CellDiff],
          formula_differences: T::Array[::Oxcel::Diff::CellDiff],
          merged_differences: T::Hash[::String, T::Hash[::Symbol, T::Array[[::Integer, ::Integer, ::Integer, ::Integer]]]],
          truncated: T::Boolean,
          cell_truncated: T.nilable(T::Boolean),
          formula_truncated: T.nilable(T::Boolean),
          sheets_matched: T.nilable(T::Boolean),
          compared_sheets: T.nilable(T::Array[::String]),
          missing_sheets: T.nilable(T::Array[::String]),
          sheet_type_mismatches: T.nilable(T::Array[::String])
        ).void
      end
      def initialize(
        left_sheets:,
        right_sheets:,
        differences:,
        formula_differences: T.unsafe(nil),
        merged_differences: T.unsafe(nil),
        truncated: T.unsafe(nil),
        cell_truncated: T.unsafe(nil),
        formula_truncated: T.unsafe(nil),
        sheets_matched: T.unsafe(nil),
        compared_sheets: T.unsafe(nil),
        missing_sheets: T.unsafe(nil),
        sheet_type_mismatches: T.unsafe(nil)
      ); end

      sig { returns(T::Array[::String]) }
      def left_sheets; end

      sig { returns(T::Array[::String]) }
      def right_sheets; end

      sig { returns(T::Array[::Oxcel::Diff::CellDiff]) }
      def differences; end

      sig { returns(T::Array[::Oxcel::Diff::CellDiff]) }
      def formula_differences; end

      sig { returns(T::Hash[::String, T::Hash[::Symbol, T::Array[[::Integer, ::Integer, ::Integer, ::Integer]]]]) }
      def merged_differences; end

      sig { returns(T::Boolean) }
      def truncated; end

      sig { returns(T::Array[::String]) }
      def missing_sheets; end

      sig { returns(T::Array[::String]) }
      def sheet_type_mismatches; end

      sig { returns(T::Boolean) }
      def sheets_match?; end

      sig { returns(T::Boolean) }
      def sheet_types_match?; end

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

      sig do
        params(
          path: T.nilable(::Oxcel::PathLike),
          summary_sheet: ::String,
          escape_formulas: T::Boolean
        ).returns(T.any(::String, ::Oxcel::PathLike))
      end
      def to_xlsx(path = T.unsafe(nil), summary_sheet: T.unsafe(nil), escape_formulas: T.unsafe(nil)); end

      sig { params(summary_sheet: ::String, escape_formulas: T::Boolean).returns(::String) }
      def to_xlsx_bytes(summary_sheet: T.unsafe(nil), escape_formulas: T.unsafe(nil)); end
    end

    sig do
      params(
        left: T.untyped,
        right: T.untyped,
        sheets: T.nilable(T.any(::String, ::Symbol, T::Array[T.any(::String, ::Symbol)])),
        format_left: ::Oxcel::FormatOption,
        format_right: ::Oxcel::FormatOption,
        max_uncompressed_size: T.nilable(::Integer),
        tolerance: ::Numeric,
        ignore_trailing_nils: T::Boolean,
        coerce_integers: T.nilable(T::Boolean),
        max_diffs: T.nilable(::Integer),
        check_formulas: T::Boolean,
        check_merged: T::Boolean
      ).returns(::Oxcel::Diff::Result)
    end
    def self.compare(
      left,
      right,
      sheets: T.unsafe(nil),
      format_left: T.unsafe(nil),
      format_right: T.unsafe(nil),
      max_uncompressed_size: T.unsafe(nil),
      tolerance: T.unsafe(nil),
      ignore_trailing_nils: T.unsafe(nil),
      coerce_integers: T.unsafe(nil),
      max_diffs: T.unsafe(nil),
      check_formulas: T.unsafe(nil),
      check_merged: T.unsafe(nil)
    ); end
  end

  module Rails
    MIME_TYPE = T.let(T.unsafe(nil), ::String)

    sig { void }
    def self.install!; end
  end

  module Schema
    mixes_in_class_methods(::Oxcel::Schema::ClassMethods)

    MAX_SHEET_NAME_LENGTH = T.let(T.unsafe(nil), ::Integer)
    SUPPORTED_TYPES = T.let(T.unsafe(nil), T::Array[::Symbol])
    AUTO_HEADER_SCAN_LIMIT = T.let(T.unsafe(nil), ::Integer)
    TRUE_STRINGS = T.let(T.unsafe(nil), T::Array[::String])
    FALSE_STRINGS = T.let(T.unsafe(nil), T::Array[::String])

    module Messages
      DEFAULT_LOCALE = T.let(T.unsafe(nil), ::Symbol)
      CATALOG = T.let(T.unsafe(nil), T::Hash[::Symbol, T::Hash[::Symbol, ::String]])
      ERROR_SHEET_HEADERS = T.let(T.unsafe(nil), T::Hash[::Symbol, T::Array[::String]])

      sig { params(locale: T.any(::Symbol, ::String), translations: T::Hash[T.any(::Symbol, ::String), ::String]).returns(T::Hash[::Symbol, ::String]) }
      def self.register(locale, translations); end

      sig { returns(T::Hash[::Symbol, T::Hash[::Symbol, ::String]]) }
      def self.reset_custom_catalogs!; end

      sig { returns(T::Array[::Symbol]) }
      def self.available_locales; end

      sig { params(locale: T.nilable(T.any(::Symbol, ::String))).returns(::Symbol) }
      def self.normalize_locale(locale); end

      sig { params(code: T.any(::Symbol, ::String), locale: T.nilable(T.any(::Symbol, ::String)), params: T.untyped).returns(::String) }
      def self.format(code, locale: T.unsafe(nil), **params); end

      sig { params(locale: T.nilable(T.any(::Symbol, ::String))).returns(T::Array[::String]) }
      def self.error_sheet_headers(locale: T.unsafe(nil)); end
    end

    class Issue
      sig do
        params(
          row: ::Integer,
          col: ::Integer,
          column: ::Symbol,
          value: T.untyped,
          message: ::String,
          code: T.nilable(T.any(::Symbol, ::String)),
          params: T.nilable(T::Hash[::Symbol, T.untyped])
        ).void
      end
      def initialize(row:, col:, column:, value:, message:, code: T.unsafe(nil), params: T.unsafe(nil)); end

      sig { returns(::Integer) }
      def row; end

      sig { returns(::Integer) }
      def col; end

      sig { returns(::Symbol) }
      def column; end

      sig { returns(T.untyped) }
      def value; end

      sig { returns(::String) }
      def message; end

      sig { returns(T.nilable(::Symbol)) }
      def code; end

      sig { returns(T::Hash[::Symbol, T.untyped]) }
      def params; end

      sig { params(locale: T.nilable(T.any(::Symbol, ::String))).returns(::String) }
      def format_message(locale: T.unsafe(nil)); end

      sig { returns(::Integer) }
      def row_number; end

      sig { returns(::String) }
      def cell_ref; end

      sig { returns(T::Hash[::Symbol, T.untyped]) }
      def to_h; end

      sig { params(other: T.untyped).returns(T::Boolean) }
      def ==(other); end

      sig { params(other: T.untyped).returns(T::Boolean) }
      def eql?(other); end

      sig { returns(::Integer) }
      def hash; end

      sig { returns(::String) }
      def to_s; end

      sig { returns(::String) }
      def inspect; end

      sig do
        params(
          path: T.nilable(::Oxcel::PathLike),
          summary_sheet: ::String,
          escape_formulas: T::Boolean
        ).returns(T.any(::String, ::Oxcel::PathLike))
      end
      def to_xlsx(path = T.unsafe(nil), summary_sheet: T.unsafe(nil), escape_formulas: T.unsafe(nil)); end

      sig { params(summary_sheet: ::String, escape_formulas: T::Boolean).returns(::String) }
      def to_xlsx_bytes(summary_sheet: T.unsafe(nil), escape_formulas: T.unsafe(nil)); end
    end

    class Result
      sig do
        params(
          rows: T::Array[T::Hash[::Symbol, T.untyped]],
          errors: T::Array[::Oxcel::Schema::Issue],
          total_rows: ::Integer,
          header_row_number: T.nilable(::Integer),
          truncated: T::Boolean,
          sheet_name: T.nilable(::String),
          source_rows: T.nilable(T::Array[T::Array[T.untyped]]),
          locale: T.nilable(T.any(::Symbol, ::String))
        ).void
      end
      def initialize(
        rows:,
        errors:,
        total_rows:,
        header_row_number: T.unsafe(nil),
        truncated: T.unsafe(nil),
        sheet_name: T.unsafe(nil),
        source_rows: T.unsafe(nil),
        locale: T.unsafe(nil)
      ); end

      sig { returns(T::Array[T::Hash[::Symbol, T.untyped]]) }
      def rows; end

      sig { returns(T::Array[::Oxcel::Schema::Issue]) }
      def errors; end

      sig { returns(::Integer) }
      def total_rows; end

      sig { returns(T.nilable(::Integer)) }
      def header_row_number; end

      sig { returns(T::Boolean) }
      def truncated; end

      sig { returns(T.nilable(::String)) }
      def sheet_name; end

      sig { returns(T.nilable(T::Array[T::Array[T.untyped]])) }
      def source_rows; end

      sig { returns(::Symbol) }
      def locale; end

      sig { returns(T::Boolean) }
      def valid?; end

      sig { returns(T::Boolean) }
      def invalid?; end

      sig { returns(T::Boolean) }
      def truncated?; end

      sig { returns(::Integer) }
      def valid_count; end

      sig { returns(::Integer) }
      def error_count; end

      sig do
        params(
          path: T.nilable(::Oxcel::PathLike),
          summary_sheet: ::String,
          locale: T.nilable(T.any(::Symbol, ::String)),
          escape_formulas: T::Boolean
        ).returns(T.any(::String, ::Oxcel::PathLike))
      end
      def error_workbook(path = T.unsafe(nil), summary_sheet: T.unsafe(nil), locale: T.unsafe(nil), escape_formulas: T.unsafe(nil)); end

      sig do
        params(
          path: ::Oxcel::PathLike,
          summary_sheet: ::String,
          locale: T.nilable(T.any(::Symbol, ::String)),
          escape_formulas: T::Boolean
        ).returns(::Oxcel::PathLike)
      end
      def write_error_workbook(path, summary_sheet: T.unsafe(nil), locale: T.unsafe(nil), escape_formulas: T.unsafe(nil)); end

      sig { returns(::String) }
      def summary; end

      sig { returns(::String) }
      def to_s; end

      sig { returns(::String) }
      def inspect; end

      sig do
        params(
          path: T.nilable(::Oxcel::PathLike),
          summary_sheet: ::String,
          escape_formulas: T::Boolean
        ).returns(T.any(::String, ::Oxcel::PathLike))
      end
      def to_xlsx(path = T.unsafe(nil), summary_sheet: T.unsafe(nil), escape_formulas: T.unsafe(nil)); end

      sig { params(summary_sheet: ::String, escape_formulas: T::Boolean).returns(::String) }
      def to_xlsx_bytes(summary_sheet: T.unsafe(nil), escape_formulas: T.unsafe(nil)); end
    end

    class Column < ::Struct
      extend T::Generic

      Elem = type_member { { fixed: T.untyped } }

      sig { returns(::Symbol) }
      def name; end

      sig { params(val: ::Symbol).returns(::Symbol) }
      def name=(val); end

      sig { returns(::String) }
      def header; end

      sig { params(val: ::String).returns(::String) }
      def header=(val); end

      sig { returns(T::Array[::String]) }
      def aliases; end

      sig { params(val: T::Array[::String]).returns(T::Array[::String]) }
      def aliases=(val); end

      sig { returns(::Symbol) }
      def type; end

      sig { params(val: ::Symbol).returns(::Symbol) }
      def type=(val); end

      sig { returns(T::Boolean) }
      def required; end

      sig { params(val: T::Boolean).returns(T::Boolean) }
      def required=(val); end

      sig { returns(T.any(T::Boolean, ::Symbol)) }
      def unique; end

      sig { params(val: T.any(T::Boolean, ::Symbol)).returns(T.any(T::Boolean, ::Symbol)) }
      def unique=(val); end

      sig { returns(T.nilable(T::Array[T.untyped])) }
      def allowed_values; end

      sig { params(val: T.nilable(T::Array[T.untyped])).returns(T.nilable(T::Array[T.untyped])) }
      def allowed_values=(val); end

      sig { returns(T.nilable(T::Array[::String])) }
      def display_values; end

      sig { params(val: T.nilable(T::Array[::String])).returns(T.nilable(T::Array[::String])) }
      def display_values=(val); end

      sig { returns(T.nilable(::Regexp)) }
      def pattern; end

      sig { params(val: T.nilable(::Regexp)).returns(T.nilable(::Regexp)) }
      def pattern=(val); end

      sig { returns(T.untyped) }
      def min; end

      sig { params(val: T.untyped).returns(T.untyped) }
      def min=(val); end

      sig { returns(T.untyped) }
      def max; end

      sig { params(val: T.untyped).returns(T.untyped) }
      def max=(val); end

      sig { returns(T::Boolean) }
      def strip; end

      sig { params(val: T::Boolean).returns(T::Boolean) }
      def strip=(val); end

      sig { returns(T::Boolean) }
      def strip_commas; end

      sig { params(val: T::Boolean).returns(T::Boolean) }
      def strip_commas=(val); end

      sig { returns(T::Boolean) }
      def strip_currency; end

      sig { params(val: T::Boolean).returns(T::Boolean) }
      def strip_currency=(val); end

      sig { returns(T::Boolean) }
      def normalize_zenkaku; end

      sig { params(val: T::Boolean).returns(T::Boolean) }
      def normalize_zenkaku=(val); end

      sig { returns(T.untyped) }
      def default; end

      sig { params(val: T.untyped).returns(T.untyped) }
      def default=(val); end

      sig { returns(T.nilable(::Numeric)) }
      def width; end

      sig { params(val: T.nilable(::Numeric)).returns(T.nilable(::Numeric)) }
      def width=(val); end

      sig { returns(T.nilable(::String)) }
      def num_format; end

      sig { params(val: T.nilable(::String)).returns(T.nilable(::String)) }
      def num_format=(val); end

      sig { returns(T.nilable(::String)) }
      def note; end

      sig { params(val: T.nilable(::String)).returns(T.nilable(::String)) }
      def note=(val); end

      sig { returns(T.nilable(::Proc)) }
      def validator; end

      sig { params(val: T.nilable(::Proc)).returns(T.nilable(::Proc)) }
      def validator=(val); end
    end

    class Config
      sig { returns(T::Array[::Oxcel::Schema::Column]) }
      def columns; end

      sig { params(val: T::Array[::Oxcel::Schema::Column]).returns(T::Array[::Oxcel::Schema::Column]) }
      def columns=(val); end

      sig { returns(T.nilable(::String)) }
      def sheet_name; end

      sig { params(val: T.nilable(::String)).returns(T.nilable(::String)) }
      def sheet_name=(val); end

      sig { returns(T.any(::Symbol, ::Integer)) }
      def header_row; end

      sig { params(val: T.any(::Symbol, ::Integer)).returns(T.any(::Symbol, ::Integer)) }
      def header_row=(val); end

      sig { returns(T::Boolean) }
      def expand_merged; end

      sig { params(val: T::Boolean).returns(T::Boolean) }
      def expand_merged=(val); end

      sig { returns(T::Boolean) }
      def escape_formulas; end

      sig { params(val: T::Boolean).returns(T::Boolean) }
      def escape_formulas=(val); end

      sig { returns(T::Boolean) }
      def freeze_header; end

      sig { params(val: T::Boolean).returns(T::Boolean) }
      def freeze_header=(val); end

      sig { returns(T::Boolean) }
      def autofilter; end

      sig { params(val: T::Boolean).returns(T::Boolean) }
      def autofilter=(val); end

      sig { returns(T.nilable(T::Boolean)) }
      def strict_sheet; end

      sig { params(val: T.nilable(T::Boolean)).returns(T.nilable(T::Boolean)) }
      def strict_sheet=(val); end

      sig { returns(T.nilable(::Symbol)) }
      def duplicate_headers; end

      sig { params(val: T.nilable(::Symbol)).returns(T.nilable(::Symbol)) }
      def duplicate_headers=(val); end

      sig { returns(T::Boolean) }
      def strict; end

      sig { params(val: T::Boolean).returns(T::Boolean) }
      def strict=(val); end

      sig { returns(T.nilable(::Symbol)) }
      def locale; end

      sig { params(val: T.nilable(::Symbol)).returns(T.nilable(::Symbol)) }
      def locale=(val); end

      sig { returns(::Oxcel::Schema::Config) }
      def deep_copy; end
    end

    module ClassMethods
      sig { returns(::Oxcel::Schema::Config) }
      def _oxcel_schema_config; end

      sig { returns(T::Array[::Oxcel::Schema::Column]) }
      def _oxcel_schema_columns; end

      sig { params(name: T.nilable(T.any(::String, ::Symbol))).returns(::String) }
      def sheet_name(name = T.unsafe(nil)); end

      sig { params(row: T.nilable(T.any(::Symbol, ::Integer))).returns(T.any(::Symbol, ::Integer)) }
      def header_row(row = T.unsafe(nil)); end

      sig { params(enabled: T.nilable(T::Boolean)).returns(T::Boolean) }
      def expand_merged(enabled = T.unsafe(nil)); end

      sig { params(enabled: T.nilable(T::Boolean)).returns(T::Boolean) }
      def escape_formulas(enabled = T.unsafe(nil)); end

      sig { params(enabled: T.nilable(T::Boolean)).returns(T::Boolean) }
      def freeze_header(enabled = T.unsafe(nil)); end

      sig { params(enabled: T.nilable(T::Boolean)).returns(T::Boolean) }
      def autofilter(enabled = T.unsafe(nil)); end

      sig { params(enabled: T.nilable(T::Boolean)).returns(T.nilable(T::Boolean)) }
      def strict_sheet(enabled = T.unsafe(nil)); end

      sig { params(policy: T.nilable(T.any(::Symbol, ::String))).returns(T.nilable(::Symbol)) }
      def duplicate_headers(policy = T.unsafe(nil)); end

      sig { params(enabled: T.nilable(T::Boolean)).returns(T::Boolean) }
      def strict(enabled = T.unsafe(nil)); end

      sig { params(loc: T.nilable(T.any(::Symbol, ::String))).returns(T.nilable(::Symbol)) }
      def locale(loc = T.unsafe(nil)); end

      sig do
        params(
          name: T.any(::Symbol, ::String),
          header: T.nilable(::String),
          aliases: T.untyped,
          type: T.any(::Symbol, ::String),
          required: T::Boolean,
          unique: T.nilable(T.any(T::Boolean, ::Symbol, ::String)),
          in: T.nilable(T::Enumerable[T.untyped]),
          pattern: T.nilable(::Regexp),
          min: T.untyped,
          max: T.untyped,
          strip: T::Boolean,
          strip_commas: T::Boolean,
          strip_currency: T::Boolean,
          normalize_zenkaku: T::Boolean,
          default: T.untyped,
          width: T.nilable(::Numeric),
          num_format: T.nilable(::String),
          text_format: T::Boolean,
          note: T.nilable(::String),
          validate: T.untyped
        ).returns(::Oxcel::Schema::Column)
      end
      def column(
        name,
        header: T.unsafe(nil),
        aliases: T.unsafe(nil),
        type: T.unsafe(nil),
        required: T.unsafe(nil),
        unique: T.unsafe(nil),
        in: T.unsafe(nil),
        pattern: T.unsafe(nil),
        min: T.unsafe(nil),
        max: T.unsafe(nil),
        strip: T.unsafe(nil),
        strip_commas: T.unsafe(nil),
        strip_currency: T.unsafe(nil),
        normalize_zenkaku: T.unsafe(nil),
        default: T.unsafe(nil),
        width: T.unsafe(nil),
        num_format: T.unsafe(nil),
        text_format: T.unsafe(nil),
        note: T.unsafe(nil),
        validate: T.unsafe(nil)
      ); end

      sig do
        params(
          path: ::Oxcel::PathLike,
          sample_rows: T::Array[T.untyped],
          dropdown_rows: T.nilable(::Integer)
        ).returns(::Oxcel::PathLike)
      end
      def write_template(path, sample_rows: T.unsafe(nil), dropdown_rows: T.unsafe(nil)); end

      sig { params(sample_rows: T::Array[T.untyped], dropdown_rows: T.nilable(::Integer)).returns(::String) }
      def template_bytes(sample_rows: T.unsafe(nil), dropdown_rows: T.unsafe(nil)); end

      sig do
        params(
          path_or_io: T.untyped,
          sheet: ::Oxcel::SheetSelector,
          format: ::Oxcel::FormatOption,
          password: T.nilable(::String),
          max_uncompressed_size: T.nilable(::Integer),
          max_errors: T.nilable(::Integer),
          strict_sheet: T.nilable(T::Boolean),
          duplicate_headers: T.nilable(T.any(::Symbol, ::String)),
          strict: T.nilable(T::Boolean),
          locale: T.nilable(T.any(::Symbol, ::String))
        ).returns(::Oxcel::Schema::Result)
      end
      def import(
        path_or_io,
        sheet: T.unsafe(nil),
        format: T.unsafe(nil),
        password: T.unsafe(nil),
        max_uncompressed_size: T.unsafe(nil),
        max_errors: T.unsafe(nil),
        strict_sheet: T.unsafe(nil),
        duplicate_headers: T.unsafe(nil),
        strict: T.unsafe(nil),
        locale: T.unsafe(nil)
      ); end

      sig do
        params(
          bytes: ::String,
          sheet: ::Oxcel::SheetSelector,
          format: ::Oxcel::FormatOption,
          password: T.nilable(::String),
          max_uncompressed_size: T.nilable(::Integer),
          max_errors: T.nilable(::Integer),
          strict_sheet: T.nilable(T::Boolean),
          duplicate_headers: T.nilable(T.any(::Symbol, ::String)),
          strict: T.nilable(T::Boolean),
          locale: T.nilable(T.any(::Symbol, ::String))
        ).returns(::Oxcel::Schema::Result)
      end
      def import_bytes(
        bytes,
        sheet: T.unsafe(nil),
        format: T.unsafe(nil),
        password: T.unsafe(nil),
        max_uncompressed_size: T.unsafe(nil),
        max_errors: T.unsafe(nil),
        strict_sheet: T.unsafe(nil),
        duplicate_headers: T.unsafe(nil),
        strict: T.unsafe(nil),
        locale: T.unsafe(nil)
      ); end

      sig do
        params(
          path_or_io: T.untyped,
          sheet: ::Oxcel::SheetSelector,
          format: ::Oxcel::FormatOption,
          password: T.nilable(::String),
          max_uncompressed_size: T.nilable(::Integer),
          on_error: T.untyped,
          strict_sheet: T.nilable(T::Boolean),
          duplicate_headers: T.nilable(T.any(::Symbol, ::String)),
          strict: T.nilable(T::Boolean),
          locale: T.nilable(T.any(::Symbol, ::String)),
          block: T.nilable(T.proc.params(row: T::Hash[::Symbol, T.untyped], line_number: ::Integer).void)
        ).returns(T.nilable(T::Enumerator[[T::Hash[::Symbol, T.untyped], ::Integer]]))
      end
      def each_valid_row(
        path_or_io,
        sheet: T.unsafe(nil),
        format: T.unsafe(nil),
        password: T.unsafe(nil),
        max_uncompressed_size: T.unsafe(nil),
        on_error: T.unsafe(nil),
        strict_sheet: T.unsafe(nil),
        duplicate_headers: T.unsafe(nil),
        strict: T.unsafe(nil),
        locale: T.unsafe(nil),
        &block
      ); end

      sig do
        params(
          bytes: ::String,
          sheet: ::Oxcel::SheetSelector,
          format: ::Oxcel::FormatOption,
          password: T.nilable(::String),
          max_uncompressed_size: T.nilable(::Integer),
          on_error: T.untyped,
          strict_sheet: T.nilable(T::Boolean),
          duplicate_headers: T.nilable(T.any(::Symbol, ::String)),
          strict: T.nilable(T::Boolean),
          locale: T.nilable(T.any(::Symbol, ::String)),
          block: T.nilable(T.proc.params(row: T::Hash[::Symbol, T.untyped], line_number: ::Integer).void)
        ).returns(T.nilable(T::Enumerator[[T::Hash[::Symbol, T.untyped], ::Integer]]))
      end
      def each_valid_row_bytes(
        bytes,
        sheet: T.unsafe(nil),
        format: T.unsafe(nil),
        password: T.unsafe(nil),
        max_uncompressed_size: T.unsafe(nil),
        on_error: T.unsafe(nil),
        strict_sheet: T.unsafe(nil),
        duplicate_headers: T.unsafe(nil),
        strict: T.unsafe(nil),
        locale: T.unsafe(nil),
        &block
      ); end
    end
  end

  module Template
    sig do
      params(
        template: T.untyped,
        data: T.nilable(T::Hash[T.untyped, T.untyped]),
        escape_formulas: T.nilable(T::Boolean),
        large_integers: T.nilable(T.any(::Symbol, ::String)),
        on_truncate: T.nilable(T.any(::Symbol, ::String)),
        strict: T::Boolean
      ).returns(::String)
    end
    def self.render_bytes(
      template,
      data = T.unsafe(nil),
      escape_formulas: T.unsafe(nil),
      large_integers: T.unsafe(nil),
      on_truncate: T.unsafe(nil),
      strict: T.unsafe(nil)
    ); end

    sig do
      params(
        template: T.untyped,
        data: T.nilable(T::Hash[T.untyped, T.untyped]),
        to: ::Oxcel::PathLike,
        escape_formulas: T.nilable(T::Boolean),
        large_integers: T.nilable(T.any(::Symbol, ::String)),
        on_truncate: T.nilable(T.any(::Symbol, ::String)),
        strict: T::Boolean
      ).returns(::Oxcel::PathLike)
    end
    def self.render(
      template,
      data = T.unsafe(nil),
      to:,
      escape_formulas: T.unsafe(nil),
      large_integers: T.unsafe(nil),
      on_truncate: T.unsafe(nil),
      strict: T.unsafe(nil)
    ); end
  end

  class CLI
    sig { params(argv: T::Array[::String], stdout: T.untyped, stderr: T.untyped).returns(::Integer) }
    def self.run(argv = T.unsafe(nil), stdout: T.unsafe(nil), stderr: T.unsafe(nil)); end

    sig { params(stdout: T.untyped, stderr: T.untyped).void }
    def initialize(stdout: T.unsafe(nil), stderr: T.unsafe(nil)); end

    sig { params(argv: T::Array[::String]).returns(::Integer) }
    def run(argv); end
  end

  module Testing
    module Helpers
      sig { params(source: T.untyped).returns(::Oxcel::Reader) }
      def self.open_source(source); end

      sig { params(source: T.untyped, block: T.proc.params(reader: ::Oxcel::Reader).returns(T.untyped)).returns(T.untyped) }
      def self.with_reader(source, &block); end
    end

    module MinitestAssertions
      sig do
        params(
          expected: T.untyped,
          actual: T.untyped,
          tolerance: ::Numeric,
          check_formulas: T::Boolean,
          check_merged: T::Boolean,
          message: T.nilable(::String)
        ).void
      end
      def assert_xlsx_equal(
        expected,
        actual,
        tolerance: T.unsafe(nil),
        check_formulas: T.unsafe(nil),
        check_merged: T.unsafe(nil),
        message: T.unsafe(nil)
      ); end

      sig { params(source: T.untyped, sheet_name: T.any(::String, ::Symbol), message: T.nilable(::String)).void }
      def assert_xlsx_sheet(source, sheet_name, message = T.unsafe(nil)); end

      sig do
        params(
          source: T.untyped,
          expected_rows: T::Array[T::Array[T.untyped]],
          sheet: ::Oxcel::SheetSelector,
          coerce_integers: T.nilable(T::Boolean),
          expand_merged: T::Boolean,
          message: T.nilable(::String)
        ).void
      end
      def assert_xlsx_rows(
        source,
        expected_rows,
        sheet: T.unsafe(nil),
        coerce_integers: T.unsafe(nil),
        expand_merged: T.unsafe(nil),
        message: T.unsafe(nil)
      ); end

      sig do
        params(
          source: T.untyped,
          col: ::Integer,
          expected_format: T.nilable(::String),
          sheet: ::Oxcel::SheetSelector,
          message: T.nilable(::String)
        ).void
      end
      def assert_xlsx_column_format(
        source,
        col,
        expected_format,
        sheet: T.unsafe(nil),
        message: T.unsafe(nil)
      ); end

      sig do
        params(
          source: T.untyped,
          row: ::Integer,
          col: ::Integer,
          expected_format: T.nilable(::String),
          sheet: ::Oxcel::SheetSelector,
          message: T.nilable(::String)
        ).void
      end
      def assert_xlsx_cell_format(
        source,
        row,
        col,
        expected_format,
        sheet: T.unsafe(nil),
        message: T.unsafe(nil)
      ); end
    end

    class SheetMatcher
      sig { params(sheet_name: T.any(::String, ::Symbol)).void }
      def initialize(sheet_name); end

      sig do
        params(
          expected_rows: T::Array[T::Array[T.untyped]],
          coerce_integers: T.nilable(T::Boolean),
          expand_merged: T::Boolean
        ).returns(T.self_type)
      end
      def with_rows(expected_rows, coerce_integers: T.unsafe(nil), expand_merged: T.unsafe(nil)); end

      sig { params(col: ::Integer, expected_format: T.nilable(::String)).returns(T.self_type) }
      def with_column_format(col, expected_format); end

      sig { params(row: ::Integer, col: ::Integer, expected_format: T.nilable(::String)).returns(T.self_type) }
      def with_cell_format(row, col, expected_format); end

      sig { params(actual: T.untyped).returns(T::Boolean) }
      def matches?(actual); end

      sig { returns(::String) }
      def failure_message; end

      sig { returns(::String) }
      def failure_message_when_negated; end
    end

    module RSpecMatchers
      sig { params(sheet_name: T.any(::String, ::Symbol)).returns(::Oxcel::Testing::SheetMatcher) }
      def have_sheet(sheet_name); end
    end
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

        sig { params(other: T.untyped).returns(T::Boolean) }
        def eql?(other); end

        sig { returns(::Integer) }
        def hash; end
      end

      class Sheet
        sig do
          params(
            reader: ::Oxcel::Reader,
            name: ::String,
            coerce_integers: T.nilable(T::Boolean),
            expand_merged: T::Boolean
          ).void
        end
        def initialize(reader, name, coerce_integers: T.unsafe(nil), expand_merged: T.unsafe(nil)); end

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

        sig { params(row_number: ::Integer).returns(T::Array[::Oxcel::CellValue]) }
        def row(row_number); end

        sig { params(row_number: ::Integer, col: T.any(::Integer, ::String, ::Symbol)).returns(::Oxcel::CellValue) }
        def cell(row_number, col); end

        sig do
          params(
            offset: ::Integer,
            max_rows: T.nilable(::Integer),
            pad_cells: T::Boolean,
            block: T.nilable(T.proc.params(row: T::Array[::Oxcel::Compat::Roo::Cell]).void)
          ).returns(T.nilable(T::Enumerator[T::Array[::Oxcel::Compat::Roo::Cell]]))
        end
        def each_row_streaming(offset: T.unsafe(nil), max_rows: T.unsafe(nil), pad_cells: T.unsafe(nil), &block); end

        sig { params(options: T::Hash[T.untyped, T.untyped], kwargs: T.untyped).returns(T::Array[T.untyped]) }
        def parse(options = T.unsafe(nil), **kwargs); end

        sig do
          params(
            headers: T.nilable(T::Hash[T.untyped, T.untyped]),
            block: T.nilable(T.proc.params(row: T.untyped).void)
          ).returns(T.nilable(T::Enumerator[T.untyped]))
        end
        def each(headers = T.unsafe(nil), &block); end

        sig { params(separator: ::String).returns(::String) }
        def to_csv(separator = T.unsafe(nil)); end
      end

      class Excelx
        sig do
          params(
            path_or_io: T.untyped,
            file_warning: ::Symbol,
            extension: ::Oxcel::FormatOption,
            password: T.nilable(::String),
            coerce_integers: T.nilable(T::Boolean),
            expand_merged: T::Boolean
          ).void
        end
        def initialize(
          path_or_io,
          file_warning: T.unsafe(nil),
          extension: T.unsafe(nil),
          password: T.unsafe(nil),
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

        sig { params(row_number: ::Integer).returns(T::Array[::Oxcel::CellValue]) }
        def row(row_number); end

        sig { params(row_number: ::Integer, col: T.any(::Integer, ::String, ::Symbol)).returns(::Oxcel::CellValue) }
        def cell(row_number, col); end

        sig do
          params(
            offset: ::Integer,
            max_rows: T.nilable(::Integer),
            pad_cells: T::Boolean,
            block: T.nilable(T.proc.params(row: T::Array[::Oxcel::Compat::Roo::Cell]).void)
          ).returns(T.nilable(T::Enumerator[T::Array[::Oxcel::Compat::Roo::Cell]]))
        end
        def each_row_streaming(offset: T.unsafe(nil), max_rows: T.unsafe(nil), pad_cells: T.unsafe(nil), &block); end

        sig { params(options: T::Hash[T.untyped, T.untyped], kwargs: T.untyped).returns(T::Array[T.untyped]) }
        def parse(options = T.unsafe(nil), **kwargs); end

        sig do
          params(
            headers: T.nilable(T::Hash[T.untyped, T.untyped]),
            block: T.nilable(T.proc.params(row: T.untyped).void)
          ).returns(T.nilable(T::Enumerator[T.untyped]))
        end
        def each(headers = T.unsafe(nil), &block); end

        sig { params(sheet_name: ::Oxcel::SheetSelector, separator: ::String).returns(::String) }
        def to_csv(sheet_name = T.unsafe(nil), separator = T.unsafe(nil)); end

        sig { returns(NilClass) }
        def close; end
      end

      module Spreadsheet
        sig do
          params(
            path_or_io: T.untyped,
            options: T::Hash[T.untyped, T.untyped],
            kwargs: T.untyped,
            block: T.nilable(T.proc.params(workbook: ::Oxcel::Compat::Roo::Excelx).returns(T.untyped))
          ).returns(T.untyped)
        end
        def self.open(path_or_io, options = T.unsafe(nil), **kwargs, &block); end
      end
    end

    module Caxlsx
      class Styles
        BUILTIN_NUM_FMTS = T.let(T.unsafe(nil), T::Hash[::Integer, ::String])

        sig { params(oxcel_workbook: ::Oxcel::Workbook).void }
        def initialize(oxcel_workbook); end

        sig { params(options: T.untyped).returns(::Oxcel::Style) }
        def add_style(**options); end
      end

      class Pane
        sig { void }
        def initialize; end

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
        sig { params(oxcel_sheet: ::Oxcel::Sheet).void }
        def initialize(oxcel_sheet); end

        sig { params(block: T.nilable(T.proc.params(pane: ::Oxcel::Compat::Caxlsx::Pane).void)).returns(::Oxcel::Compat::Caxlsx::Pane) }
        def pane(&block); end

        sig { void }
        def apply_pane!; end
      end

      class Worksheet
        sig { params(oxcel_sheet: ::Oxcel::Sheet, constant_memory: T::Boolean).void }
        def initialize(oxcel_sheet, constant_memory: T.unsafe(nil)); end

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

        sig { params(range_str: ::String, text: T.untyped, style: ::Oxcel::StyleOption).returns(T.self_type) }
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

        sig { params(range_str: ::String, opts: T::Hash[T.any(::Symbol, ::String), T.untyped], kwargs: T.untyped).returns(T.self_type) }
        def add_data_validation(range_str, opts = T.unsafe(nil), **kwargs); end

        sig { params(autowidth: T::Boolean).void }
        def finalize!(autowidth: T.unsafe(nil)); end
      end

      class Workbook
        sig { params(oxcel_workbook: ::Oxcel::Workbook, constant_memory: T::Boolean).void }
        def initialize(oxcel_workbook, constant_memory: T.unsafe(nil)); end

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
            name: T.nilable(T.any(::String, ::Symbol)),
            constant_memory: T::Boolean,
            block: T.nilable(T.proc.params(sheet: ::Oxcel::Compat::Caxlsx::Worksheet).void)
          ).returns(::Oxcel::Compat::Caxlsx::Worksheet)
        end
        def add_worksheet(name: T.unsafe(nil), constant_memory: T.unsafe(nil), &block); end
      end

      class Package
        sig do
          params(
            constant_memory: T::Boolean,
            escape_formulas: T.nilable(T::Boolean),
            block: T.nilable(T.proc.params(package: ::Oxcel::Compat::Caxlsx::Package).void)
          ).void
        end
        def initialize(constant_memory: T.unsafe(nil), escape_formulas: T.unsafe(nil), &block); end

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

        sig { params(path: ::Oxcel::PathLike).returns(T::Boolean) }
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
        format: ::Oxcel::FormatOption,
        password: T.nilable(::String),
        max_uncompressed_size: T.nilable(::Integer),
        block: T.nilable(T.proc.params(reader: ::Oxcel::Reader).returns(T.untyped))
      ).returns(T.untyped)
    end
    def open(path_or_io, format: T.unsafe(nil), password: T.unsafe(nil), max_uncompressed_size: T.unsafe(nil), &block); end

    sig do
      params(
        bytes: ::String,
        format: ::Oxcel::FormatOption,
        password: T.nilable(::String),
        max_uncompressed_size: T.nilable(::Integer),
        block: T.nilable(T.proc.params(reader: ::Oxcel::Reader).returns(T.untyped))
      ).returns(T.untyped)
    end
    def open_bytes(bytes, format: T.unsafe(nil), password: T.unsafe(nil), max_uncompressed_size: T.unsafe(nil), &block); end

    sig do
      params(
        path_or_io: T.untyped,
        format: ::Oxcel::FormatOption,
        password: T.nilable(::String),
        max_uncompressed_size: T.nilable(::Integer)
      ).returns(T::Array[::String])
    end
    def sheet_names(path_or_io, format: T.unsafe(nil), password: T.unsafe(nil), max_uncompressed_size: T.unsafe(nil)); end

    sig do
      params(
        path_or_io: T.untyped,
        sheet: ::Oxcel::SheetSelector,
        format: ::Oxcel::FormatOption,
        password: T.nilable(::String),
        max_uncompressed_size: T.nilable(::Integer),
        coerce_integers: T.nilable(T::Boolean),
        expand_merged: T::Boolean
      ).returns(T::Array[T::Array[::Oxcel::CellValue]])
    end
    def read(
      path_or_io,
      sheet: T.unsafe(nil),
      format: T.unsafe(nil),
      password: T.unsafe(nil),
      max_uncompressed_size: T.unsafe(nil),
      coerce_integers: T.unsafe(nil),
      expand_merged: T.unsafe(nil)
    ); end

    sig do
      params(
        path_or_io: T.untyped,
        sheet: ::Oxcel::SheetSelector,
        format: ::Oxcel::FormatOption,
        password: T.nilable(::String),
        max_uncompressed_size: T.nilable(::Integer),
        coerce_integers: T.nilable(T::Boolean),
        skip_empty: T::Boolean,
        expand_merged: T::Boolean,
        preserve_leading_empty: T::Boolean,
        pad_to: T.nilable(::Integer),
        max_rows: T.nilable(::Integer),
        block: T.nilable(T.proc.params(row: T::Array[::Oxcel::CellValue]).void)
      ).returns(T.nilable(T::Enumerator[T::Array[::Oxcel::CellValue]]))
    end
    def each_row(
      path_or_io,
      sheet: T.unsafe(nil),
      format: T.unsafe(nil),
      password: T.unsafe(nil),
      max_uncompressed_size: T.unsafe(nil),
      coerce_integers: T.unsafe(nil),
      skip_empty: T.unsafe(nil),
      expand_merged: T.unsafe(nil),
      preserve_leading_empty: T.unsafe(nil),
      pad_to: T.unsafe(nil),
      max_rows: T.unsafe(nil),
      &block
    ); end

    sig do
      params(
        path_or_io: T.untyped,
        sheet: ::Oxcel::SheetSelector,
        format: ::Oxcel::FormatOption,
        password: T.nilable(::String),
        max_uncompressed_size: T.nilable(::Integer),
        headers: T.nilable(T::Array[T.untyped]),
        coerce_integers: T.nilable(T::Boolean),
        symbolize_keys: T::Boolean,
        skip_empty: T::Boolean,
        expand_merged: T::Boolean,
        duplicate_headers: T.nilable(T.any(::Symbol, ::String)),
        strict: T::Boolean,
        max_rows: T.nilable(::Integer),
        block: T.nilable(T.proc.params(row: T::Hash[T.any(::String, ::Symbol), ::Oxcel::CellValue]).void)
      ).returns(T.nilable(T::Enumerator[T::Hash[T.any(::String, ::Symbol), ::Oxcel::CellValue]]))
    end
    def each_hash(
      path_or_io,
      sheet: T.unsafe(nil),
      format: T.unsafe(nil),
      password: T.unsafe(nil),
      max_uncompressed_size: T.unsafe(nil),
      headers: T.unsafe(nil),
      coerce_integers: T.unsafe(nil),
      symbolize_keys: T.unsafe(nil),
      skip_empty: T.unsafe(nil),
      expand_merged: T.unsafe(nil),
      duplicate_headers: T.unsafe(nil),
      strict: T.unsafe(nil),
      max_rows: T.unsafe(nil),
      &block
    ); end

    sig do
      params(
        path: ::Oxcel::PathLike,
        constant_memory: T.nilable(T::Boolean),
        escape_formulas: T.nilable(T::Boolean),
        large_integers: T.nilable(T.any(::Symbol, ::String)),
        on_truncate: T.nilable(T.any(::Symbol, ::String)),
        strict: T::Boolean,
        block: T.nilable(T.proc.params(workbook: ::Oxcel::Workbook).void)
      ).returns(::Oxcel::PathLike)
    end
    def write(
      path,
      constant_memory: T.unsafe(nil),
      escape_formulas: T.unsafe(nil),
      large_integers: T.unsafe(nil),
      on_truncate: T.unsafe(nil),
      strict: T.unsafe(nil),
      &block
    ); end

    sig do
      params(
        constant_memory: T.nilable(T::Boolean),
        escape_formulas: T.nilable(T::Boolean),
        large_integers: T.nilable(T.any(::Symbol, ::String)),
        on_truncate: T.nilable(T.any(::Symbol, ::String)),
        strict: T::Boolean,
        block: T.nilable(T.proc.params(workbook: ::Oxcel::Workbook).void)
      ).returns(::String)
    end
    def to_bytes(
      constant_memory: T.unsafe(nil),
      escape_formulas: T.unsafe(nil),
      large_integers: T.unsafe(nil),
      on_truncate: T.unsafe(nil),
      strict: T.unsafe(nil),
      &block
    ); end

    sig { params(expression: T.untyped).returns(::Oxcel::Formula) }
    def formula(expression); end

    sig { params(url: T.untyped, text: T.untyped).returns(::Oxcel::Hyperlink) }
    def link(url, text = T.unsafe(nil)); end

    sig { params(value: T.untyped, style: T.nilable(::Oxcel::Style)).returns(::Oxcel::Cell) }
    def cell(value, style: T.unsafe(nil)); end

    sig { params(segments: T::Array[T.untyped]).returns(::Oxcel::RichText) }
    def rich_text(segments); end

    sig do
      params(
        left: T.untyped,
        right: T.untyped,
        sheets: T.nilable(T.any(::String, ::Symbol, T::Array[T.any(::String, ::Symbol)])),
        format_left: ::Oxcel::FormatOption,
        format_right: ::Oxcel::FormatOption,
        max_uncompressed_size: T.nilable(::Integer),
        tolerance: ::Numeric,
        ignore_trailing_nils: T::Boolean,
        coerce_integers: T.nilable(T::Boolean),
        max_diffs: T.nilable(::Integer),
        check_formulas: T::Boolean,
        check_merged: T::Boolean
      ).returns(::Oxcel::Diff::Result)
    end
    def diff(
      left,
      right,
      sheets: T.unsafe(nil),
      format_left: T.unsafe(nil),
      format_right: T.unsafe(nil),
      max_uncompressed_size: T.unsafe(nil),
      tolerance: T.unsafe(nil),
      ignore_trailing_nils: T.unsafe(nil),
      coerce_integers: T.unsafe(nil),
      max_diffs: T.unsafe(nil),
      check_formulas: T.unsafe(nil),
      check_merged: T.unsafe(nil)
    ); end
  end
end
