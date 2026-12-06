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

    def autofit(cjk: false, min_width: nil, max_width: nil)
      if cjk || !min_width.nil? || !max_width.nil?
        @native.autofit_cjk(@index, min_width&.to_f, max_width&.to_f)
      else
        @native.autofit(@index)
      end
      self
    end

    def insert_image(row, col, path_or_bytes, bytes: nil, scale_width: nil, scale_height: nil, alt_text: nil, fit_to_cell: false)
      is_pathname = path_or_bytes.respond_to?(:to_path) && !path_or_bytes.is_a?(String) && !path_or_bytes.respond_to?(:pos)
      is_bytes = if !bytes.nil?
                   !!bytes
                 elsif is_pathname
                   false
                 elsif path_or_bytes.respond_to?(:read)
                   true
                 else
                   path_or_bytes.is_a?(String) && path_or_bytes.encoding == Encoding::BINARY
                 end
      source = if is_pathname
                 path_or_bytes.to_path.to_s
               elsif path_or_bytes.respond_to?(:read)
                 path_or_bytes.read.b
               elsif is_bytes
                 path_or_bytes.b
               else
                 path_or_bytes.to_s
               end

      options = {}
      options["scale_width"] = scale_width.to_f unless scale_width.nil?
      options["scale_height"] = scale_height.to_f unless scale_height.nil?
      options["alt_text"] = alt_text.to_s unless alt_text.nil?
      options["fit_to_cell"] = true if fit_to_cell
      @native.insert_image(@index, row, col, source, is_bytes, options)
      self
    end

    def add_table(first_row, first_col, last_row, last_col, name: nil, headers: nil, style: nil, total_row: nil, banded_rows: nil, autofilter: nil, header_row: nil)
      options = {}
      options["name"] = name.to_s unless name.nil?
      options["headers"] = headers.map(&:to_s) unless headers.nil?
      options["style"] = style.to_s unless style.nil?
      options["total_row"] = !!total_row unless total_row.nil?
      options["banded_rows"] = !!banded_rows unless banded_rows.nil?
      options["autofilter"] = !!autofilter unless autofilter.nil?
      options["header_row"] = !!header_row unless header_row.nil?
      @native.add_table(@index, first_row, first_col, last_row, last_col, options)
      self
    end

    def add_chart(row, col, type:, series:, title: nil, width: nil, height: nil)
      normalized_series = series.map do |entry|
        item = {}
        item["values"] = entry[:values] || entry["values"]
        categories = entry[:categories] || entry["categories"]
        name = entry[:name] || entry["name"]
        item["categories"] = categories.to_s unless categories.nil?
        item["name"] = name.to_s unless name.nil?
        item["values"] = item["values"].to_s unless item["values"].nil?
        item
      end
      options = {
        "type" => type.to_s,
        "series" => normalized_series
      }
      options["title"] = title.to_s unless title.nil?
      options["width"] = width.to_i unless width.nil?
      options["height"] = height.to_i unless height.nil?
      @native.insert_chart(@index, row, col, options)
      self
    end

    def add_conditional_format(first_row, first_col, last_row, last_col, type:, criteria: nil, value: nil, min_value: nil, max_value: nil, formula: nil, style: nil, bar_color: nil, min_color: nil, mid_color: nil, max_color: nil)
      options = { "type" => type.to_s }
      options["criteria"] = criteria.to_s unless criteria.nil?
      options["value"] = value.is_a?(Symbol) ? value.to_s : value unless value.nil?
      options["min_value"] = min_value.to_f unless min_value.nil?
      options["max_value"] = max_value.to_f unless max_value.nil?
      options["formula"] = formula.to_s unless formula.nil?
      options["format_id"] = resolve_style_id(style) unless style.nil?
      options["bar_color"] = bar_color.to_s unless bar_color.nil?
      options["min_color"] = min_color.to_s unless min_color.nil?
      options["mid_color"] = mid_color.to_s unless mid_color.nil?
      options["max_color"] = max_color.to_s unless max_color.nil?
      @native.add_conditional_format(@index, first_row, first_col, last_row, last_col, options)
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
      raise ArgumentError, "styles must be an Array or nil" unless styles.is_a?(Array)

      styles.map { |s| resolve_style_id(s) }
    end
  end
end
