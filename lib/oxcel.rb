# frozen_string_literal: true

require_relative "oxcel/version"

begin
  RUBY_VERSION =~ /(\d+\.\d+)/
  require_relative "oxcel/#{Regexp.last_match(1)}/oxcel"
rescue LoadError
  require_relative "oxcel/oxcel"
end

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

  # High-level workbook reader powered by Rust's calamine (.xlsx, .xlsm, .xlsb, .xls, .ods)
  class Reader
    attr_reader :path

    def self.from_bytes(bytes)
      obj = allocate
      obj.send(:initialize_from_native, NativeReader.open_bytes(bytes.b), nil)
      obj
    end

    def initialize(path)
      if path.respond_to?(:read)
        initialize_from_native(NativeReader.open_bytes(path.read.b), nil)
      else
        initialize_from_native(NativeReader.open(path.to_s), path.to_s)
      end
    end

    def sheet_names
      @native.sheet_names
    end

    def dimensions(sheet = nil)
      @native.dimensions(resolve_sheet(sheet))
    end

    def read(sheet = nil, coerce_integers: false)
      @native.read_sheet(resolve_sheet(sheet), !!coerce_integers)
    end

    def each_row(sheet = nil, coerce_integers: false, skip_empty: false, &block)
      return enum_for(:each_row, sheet, coerce_integers: coerce_integers, skip_empty: skip_empty) unless block_given?

      name = resolve_sheet(sheet)
      if skip_empty
        @native.each_row(name, !!coerce_integers) do |row|
          yield row unless row.all?(&:nil?)
        end
      else
        @native.each_row(name, !!coerce_integers, &block)
      end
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
    attr_reader :id

    def initialize(id)
      @id = id
    end
  end

  # Worksheet writer handle
  class Sheet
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

    def add_rows(enum, style: nil, styles: nil)
      format_id = resolve_style_id(style)
      col_format_ids = resolve_column_styles(styles)
      enum.each do |row|
        @native.write_row(@index, @row_count, row, format_id, col_format_ids)
        @row_count += 1
      end
      self
    end

    # Stream an ActiveRecord relation / Enumerable directly into rows
    def stream(enum, style: nil, styles: nil)
      format_id = resolve_style_id(style)
      col_format_ids = resolve_column_styles(styles)
      enum.each do |item|
        row = block_given? ? yield(item) : item
        @native.write_row(@index, @row_count, row, format_id, col_format_ids)
        @row_count += 1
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

    private

    def resolve_style_id(style)
      case style
      when nil
        nil
      when Style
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
      @styles[normalized] ||= Style.new(@native.add_format(normalized))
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
    def open(path_or_io)
      reader = Reader.new(path_or_io)
      block_given? ? yield(reader) : reader
    end

    def open_bytes(bytes)
      reader = Reader.from_bytes(bytes)
      block_given? ? yield(reader) : reader
    end

    def read(path_or_io, sheet: nil, coerce_integers: false)
      Reader.new(path_or_io).read(sheet, coerce_integers: coerce_integers)
    end

    def each_row(path_or_io, sheet: nil, coerce_integers: false, skip_empty: false, &block)
      Reader.new(path_or_io).each_row(sheet, coerce_integers: coerce_integers, skip_empty: skip_empty, &block)
    end

    def each_hash(path_or_io, sheet: nil, headers: nil, coerce_integers: false, symbolize_keys: false, skip_empty: true, &block)
      Reader.new(path_or_io).each_hash(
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
  end
end
