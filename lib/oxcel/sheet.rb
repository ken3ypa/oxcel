# frozen_string_literal: true

module Oxcel
  # Worksheet writer handle backed by Rust's rust_xlsxwriter.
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

      write_batched(enum, format_id, col_format_ids)
    end

    # Stream an ActiveRecord relation / Enumerable directly into batched rows
    def stream(enum, style: nil, styles: nil, &block)
      format_id = resolve_style_id(style)
      col_format_ids = resolve_column_styles(styles)
      write_batched(enum, format_id, col_format_ids, &block)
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

    def column_width(col, width)
      @native.set_column_width(@index, col, width.to_f)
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

    def add_note(row, col, text, author: nil, width: nil, height: nil)
      @native.insert_note(
        @index,
        row,
        col,
        text.to_s,
        author&.to_s,
        width&.to_i,
        height&.to_i
      )
      self
    end

    def add_dropdown(first_row, first_col, last_row, last_col, values, input_title: nil, input_message: nil, error_message: nil)
      normalized_values = values.is_a?(Array) ? values.map(&:to_s) : values
      @native.add_dropdown(
        @index,
        first_row,
        first_col,
        last_row,
        last_col,
        normalized_values,
        input_title&.to_s,
        input_message&.to_s,
        error_message&.to_s
      )
      self
    end

    # Print and page setup:
    #   sheet.page_setup(orientation: :landscape, paper_size: :a4, fit_to_pages: [1, 0],
    #                    repeat_rows: [0, 0], print_gridlines: true, header: "&CSales Report", footer: "&R&P / &N")
    def page_setup(**options)
      normalized = options.each_with_object({}) do |(k, v), acc|
        acc[k.to_s] = v.is_a?(Symbol) ? v.to_s : v
      end
      @native.set_page_setup(@index, normalized)
      self
    end

    def inspect
      "#<#{self.class.name} name=#{@name.inspect} rows=#{@row_count}>"
    end

    private

    def write_batched(enum, format_id, col_format_ids)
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
end
