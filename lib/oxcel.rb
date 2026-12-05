# frozen_string_literal: true

require "date"
require_relative "oxcel/version"

begin
  RUBY_VERSION =~ /(\d+\.\d+)/
  require_relative "oxcel/#{Regexp.last_match(1)}/oxcel"
rescue LoadError
  require_relative "oxcel/oxcel"
end

require_relative "oxcel/resource"
require_relative "oxcel/diff"

module Oxcel
  # Explicit Excel formula wrapper: Oxcel.formula("=SUM(A2:A100)")
  class Formula
    attr_reader :expression

    def initialize(expression)
      @expression = expression.to_s
    end

    def _oxcel_formula
      @expression
    end

    def to_s
      @expression
    end
  end

  # Hyperlink wrapper: Oxcel.link("https://example.com", "Example")
  class Hyperlink
    attr_reader :url, :text

    def initialize(url, text = nil)
      @url = url.to_s
      @text = text&.to_s
    end

    def _oxcel_url
      @url
    end

    def _oxcel_text
      @text
    end
  end

  # Per-cell styled value wrapper: Oxcel.cell(1200, style: money_style)
  class Cell
    attr_reader :value, :style

    def initialize(value, style: nil)
      if !style.nil? && !style.is_a?(Style)
        raise ArgumentError, "cell style must be an Oxcel::Style or nil"
      end

      @value = value
      @style = style
    end

    def _oxcel_cell_value
      @value
    end

    def _oxcel_cell_style_id
      @style&.id
    end
  end

  # High-level workbook reader powered by Rust's calamine (.xlsx, .xlsm, .xlsb, .xls, .ods).
  # Uses true O(1) streaming XML reading for .xlsx via `each_row` / `each_hash`.
  class Reader
    attr_reader :path

    def self.from_bytes(bytes, format: nil)
      obj = allocate
      obj.send(:initialize_from_native, NativeReader.open_bytes(bytes.b, format&.to_s), nil)
      obj
    end

    def initialize(path_or_io, format: nil)
      fmt = format&.to_s
      if path_or_io.respond_to?(:to_path) && !path_or_io.is_a?(String)
        p = path_or_io.to_path.to_s
        initialize_from_native(NativeReader.open(p, fmt), p)
      elsif path_or_io.respond_to?(:read)
        initialize_from_native(NativeReader.open_bytes(path_or_io.read.b, fmt), nil)
      else
        p = path_or_io.to_s
        initialize_from_native(NativeReader.open(p, fmt), p)
      end
    end

    def sheet_names
      @native.sheet_names
    end

    # Returns Array of { name: String, visibility: :visible|:hidden|:very_hidden, type: :worksheet|... }
    def sheets_metadata
      @native.sheets_metadata
    end

    def dimensions(sheet = nil)
      @native.dimensions(resolve_sheet(sheet))
    end

    # Returns Array of [first_row, first_col, last_row, last_col] (0-indexed) for .xlsx merged ranges
    def merged_regions(sheet = nil)
      @native.merged_regions(resolve_sheet(sheet))
    end

    # Returns Hash of { [row, col] => formula_string } (0-indexed coordinates)
    def formulas(sheet = nil)
      @native.formulas(resolve_sheet(sheet))
    end

    def read(sheet = nil, coerce_integers: false)
      @native.read_sheet(resolve_sheet(sheet), !!coerce_integers)
    end

    # True O(1) streaming row iterator for .xlsx (supports lazy Enumerator like `.first(10)`)
    def each_row(sheet = nil, coerce_integers: false, skip_empty: false, &block)
      return enum_for(:each_row, sheet, coerce_integers: coerce_integers, skip_empty: skip_empty) unless block_given?

      @native.each_row(resolve_sheet(sheet), !!coerce_integers, !!skip_empty, &block)
    end

    def each_hash(sheet = nil, headers: nil, coerce_integers: false, symbolize_keys: false, skip_empty: true)
      return enum_for(:each_hash, sheet, headers: headers, coerce_integers: coerce_integers, symbolize_keys: symbolize_keys, skip_empty: skip_empty) unless block_given?

      header_row = headers&.map { |h| symbolize_keys ? h.to_sym : h.to_s }
      each_row(sheet, coerce_integers: coerce_integers, skip_empty: skip_empty) do |row|
        if header_row.nil?
          header_row = row.map do |h|
            s = h.nil? ? "" : h.to_s
            symbolize_keys ? s.to_sym : s
          end
          next
        end
        hash = {}
        header_row.each_with_index do |key, idx|
          hash[key] = row[idx]
        end
        yield hash
      end
    end

    private

    def initialize_from_native(native, path)
      @native = native
      @path = path
    end

    def resolve_sheet(sheet)
      case sheet
      when nil
        sheet_names.first || raise(ArgumentError, "workbook has no sheets")
      when Integer
        sheet_names.fetch(sheet)
      else
        sheet.to_s
      end
    end
  end

  # Reusable style handle backed by a cached Rust Format
  class Style
    attr_reader :id, :workbook

    def initialize(id, workbook = nil)
      @id = id
      @workbook = workbook
    end
  end

  # Worksheet writer handle
  class Sheet
    BATCH_SIZE = 1024

    attr_reader :name, :row_count

    def initialize(native, index, name, workbook)
      @native = native
      @index = index
      @name = name
      @workbook = workbook
      @row_count = 0
    end

    # Append a row. Supports:
    # - `style:` single Oxcel::Style or Hash applied to the whole row
    # - `styles:` Array of Oxcel::Style / Hash / nil applied per column
    # - Inline `Oxcel.cell(val, style: ...)` elements inside `values`
    def add_row(values, style: nil, styles: nil)
      format_id = resolve_style_id(style)
      col_format_ids = resolve_column_styles(styles)
      @native.write_row(@index, @row_count, values, format_id, col_format_ids)
      @row_count += 1
      self
    end

    alias << add_row

    # Bulk-write rows in batched Rust FFI calls for high throughput
    def add_rows(enum, style: nil, styles: nil)
      format_id = resolve_style_id(style)
      col_format_ids = resolve_column_styles(styles)

      if enum.is_a?(Array) && enum.size <= BATCH_SIZE
        written = @native.write_rows(@index, @row_count, enum, format_id, col_format_ids)
        @row_count += written
        return self
      end

      batch = []
      enum.each do |row|
        batch << row
        if batch.size >= BATCH_SIZE
          written = @native.write_rows(@index, @row_count, batch, format_id, col_format_ids)
          @row_count += written
          batch.clear
        end
      end
      unless batch.empty?
        written = @native.write_rows(@index, @row_count, batch, format_id, col_format_ids)
        @row_count += written
      end
      self
    end

    # Stream an ActiveRecord relation / Enumerable directly into batched rows
    def stream(enum, style: nil, styles: nil)
      format_id = resolve_style_id(style)
      col_format_ids = resolve_column_styles(styles)

      batch = []
      enum.each do |item|
        batch << (block_given? ? yield(item) : item)
        if batch.size >= BATCH_SIZE
          written = @native.write_rows(@index, @row_count, batch, format_id, col_format_ids)
          @row_count += written
          batch.clear
        end
      end
      unless batch.empty?
        written = @native.write_rows(@index, @row_count, batch, format_id, col_format_ids)
        @row_count += written
      end
      self
    end

    def write_cell(row, col, value, style: nil)
      @native.write_cell(@index, row, col, value, resolve_style_id(style))
      @row_count = row + 1 if row >= @row_count
      self
    end

    def merge_range(first_row, first_col, last_row, last_col, text = "", style: nil)
      @native.merge_range(@index, first_row, first_col, last_row, last_col, text.to_s, resolve_style_id(style))
      @row_count = last_row + 1 if last_row >= @row_count
      self
    end

    def autofilter(first_row, first_col, last_row, last_col)
      @native.autofilter(@index, first_row, first_col, last_row, last_col)
      self
    end

    def column_widths(*widths)
      widths.each_with_index do |w, col|
        @native.set_column_width(@index, col, w.to_f) unless w.nil?
      end
      self
    end

    def row_height(row, height)
      @native.set_row_height(@index, row, height.to_f)
      self
    end

    def freeze_panes(row, col = 0)
      @native.set_freeze_panes(@index, row, col)
      self
    end

    def autofit
      @native.autofit(@index)
      self
    end

    def tab_color(hex)
      @native.set_tab_color(@index, hex.to_s)
      self
    end

    def gridlines(visible)
      @native.set_screen_gridlines(@index, !!visible)
      self
    end

    def protect(password: nil)
      @native.protect(@index, password&.to_s)
      self
    end

    def add_note(row, col, text)
      @native.insert_note(@index, row, col, text.to_s)
      self
    end

    def add_dropdown(first_row, first_col, last_row, last_col, values, input_title: nil, input_message: nil, error_message: nil)
      @native.add_dropdown(
        @index,
        first_row,
        first_col,
        last_row,
        last_col,
        values.map(&:to_s),
        input_title&.to_s,
        input_message&.to_s,
        error_message&.to_s
      )
      self
    end

    # Print & Page setup for B2B reports:
    #   s.page_setup(orientation: :landscape, paper_size: :a4, fit_to_pages: [1, 0],
    #                repeat_rows: [0, 0], print_gridlines: true, header: "&C売上レポート", footer: "&R&P / &N")
    def page_setup(**options)
      normalized = options.each_with_object({}) do |(k, v), acc|
        acc[k.to_s] = v.is_a?(Symbol) ? v.to_s : v
      end
      @native.set_page_setup(@index, normalized)
      self
    end

    private

    def resolve_style_id(style)
      case style
      when nil
        nil
      when Style
        if style.workbook && !style.workbook.equal?(@workbook)
          raise ArgumentError, "Oxcel::Style belongs to a different Oxcel::Workbook"
        end

        style.id
      when Hash
        @workbook.add_style(**style).id
      else
        raise ArgumentError, "style must be an Oxcel::Style, Hash, or nil"
      end
    end

    def resolve_column_styles(styles)
      return nil if styles.nil?

      styles.map { |s| resolve_style_id(s) }
    end
  end

  # High-level workbook writer powered by Rust's rust_xlsxwriter
  class Workbook
    def initialize(constant_memory: false)
      @native = NativeWriter.new
      @constant_memory = constant_memory
      @styles = {}
    end

    def add_style(**options)
      normalized = options.each_with_object({}) do |(k, v), acc|
        acc[k.to_s] = v.is_a?(Symbol) ? v.to_s : v
      end
      @styles[normalized] ||= Style.new(@native.add_format(normalized), self)
    end

    def add_sheet(name = "Sheet1", constant_memory: @constant_memory)
      idx = @native.add_sheet(name.to_s, !!constant_memory)
      sheet = Sheet.new(@native, idx, name.to_s, self)
      yield sheet if block_given?
      sheet
    end

    def save(path)
      @native.save(path.to_s)
    end

    def to_bytes
      @native.to_bytes
    end
  end

  class << self
    def open(path_or_io, format: nil)
      reader = Reader.new(path_or_io, format: format)
      block_given? ? yield(reader) : reader
    end

    def open_bytes(bytes, format: nil)
      reader = Reader.from_bytes(bytes, format: format)
      block_given? ? yield(reader) : reader
    end

    def sheet_names(path_or_io, format: nil)
      Reader.new(path_or_io, format: format).sheet_names
    end

    def read(path_or_io, sheet: nil, format: nil, coerce_integers: false)
      Reader.new(path_or_io, format: format).read(sheet, coerce_integers: coerce_integers)
    end

    def each_row(path_or_io, sheet: nil, format: nil, coerce_integers: false, skip_empty: false, &block)
      Reader.new(path_or_io, format: format).each_row(
        sheet,
        coerce_integers: coerce_integers,
        skip_empty: skip_empty,
        &block
      )
    end

    def each_hash(path_or_io, sheet: nil, format: nil, headers: nil, coerce_integers: false, symbolize_keys: false, skip_empty: true, &block)
      Reader.new(path_or_io, format: format).each_hash(
        sheet,
        headers: headers,
        coerce_integers: coerce_integers,
        symbolize_keys: symbolize_keys,
        skip_empty: skip_empty,
        &block
      )
    end

    def write(path, constant_memory: false)
      wb = Workbook.new(constant_memory: constant_memory)
      yield wb if block_given?
      wb.save(path)
      path
    end

    def to_bytes(constant_memory: false)
      wb = Workbook.new(constant_memory: constant_memory)
      yield wb if block_given?
      wb.to_bytes
    end

    def formula(expression)
      Formula.new(expression)
    end

    def link(url, text = nil)
      Hyperlink.new(url, text)
    end

    def cell(value, style: nil)
      Cell.new(value, style: style)
    end

    def diff(
      left,
      right,
      sheets: nil,
      format_left: nil,
      format_right: nil,
      tolerance: 0.0,
      ignore_trailing_nils: true,
      coerce_integers: true,
      max_diffs: 100
    )
      Diff.compare(
        left,
        right,
        sheets: sheets,
        format_left: format_left,
        format_right: format_right,
        tolerance: tolerance,
        ignore_trailing_nils: ignore_trailing_nils,
        coerce_integers: coerce_integers,
        max_diffs: max_diffs
      )
    end
  end
end
