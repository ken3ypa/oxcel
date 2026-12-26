# frozen_string_literal: true

module Oxcel
  # Worksheet writer handle backed by Rust's rust_xlsxwriter.
  class Sheet
    BATCH_SIZE = 1024

    attr_reader :name

    def initialize(native, index, name, workbook)
      @native = native
      @index = index
      @name = name
      @workbook = workbook
    end

    def row_count
      @native.sheet_row_count(@index)
    end

    def initialize_copy(_other)
      raise TypeError, "Oxcel::Sheet cannot be duplicated"
    end

    # Append a row. Supports:
    # - `style:` single Oxcel::Style or Hash applied to the whole row
    # - `styles:` Array of Oxcel::Style / Hash / nil applied per column
    # - Inline `Oxcel.cell(val, style: ...)` elements inside `values`
    VALID_CELL_TYPES = %i[auto string integer float boolean].freeze

    def add_row(values, style: nil, styles: nil, types: nil)
      format_id = resolve_style_id(style)
      col_format_ids = resolve_column_styles(styles)
      col_types = normalize_cell_types(types)
      coerced = col_types ? coerce_row_values(values, col_types) : values
      @native.write_row(@index, row_count, coerced, format_id, col_format_ids)
      self
    end
    alias << add_row

    def add_rows(enum, style: nil, styles: nil, types: nil)
      format_id = resolve_style_id(style)
      col_format_ids = resolve_column_styles(styles)
      col_types = normalize_cell_types(types)

      if enum.is_a?(Array) && enum.size <= BATCH_SIZE
        validate_row_batch(enum)
        rows = col_types ? enum.map { |row| coerce_row_values(row, col_types) } : enum
        @native.write_rows(@index, row_count, rows, format_id, col_format_ids)
        return self
      end

      write_batched(enum, format_id, col_format_ids, col_types)
    end

    def stream(enum, style: nil, styles: nil, types: nil, &block)
      format_id = resolve_style_id(style)
      col_format_ids = resolve_column_styles(styles)
      col_types = normalize_cell_types(types)
      write_batched(enum, format_id, col_format_ids, col_types, &block)
    end

    def write_cell(row, col, value, style: nil)
      validate_non_negative_int(row, "row")
      validate_non_negative_int(col, "col")
      @native.write_cell(@index, row, col, value, resolve_style_id(style))
      self
    end

    def merge_range(first_row, first_col, last_row, last_col, text = "", style: nil)
      validate_non_negative_int(first_row, "first_row")
      validate_non_negative_int(first_col, "first_col")
      validate_non_negative_int(last_row, "last_row")
      validate_non_negative_int(last_col, "last_col")
      @native.merge_range(@index, first_row, first_col, last_row, last_col, text.to_s, resolve_style_id(style))
      self
    end

    def autofilter(first_row, first_col, last_row, last_col)
      @native.autofilter(@index, first_row, first_col, last_row, last_col)
      self
    end

    def column_width(col, width)
      @native.set_column_width(@index, col, coerce_strict_float(width, "column width"))
      self
    end

    def column_style(col, style)
      validate_non_negative_int(col, "col")
      style_id = resolve_style_id(style)
      raise ArgumentError, "style cannot be nil" if style_id.nil?

      @native.set_column_format(@index, col, style_id)
      self
    end

    def column_widths(*widths)
      list = widths.size == 1 && widths[0].is_a?(Array) ? widths[0] : widths
      list.each_with_index do |w, col|
        @native.set_column_width(@index, col, coerce_strict_float(w, "column width")) unless w.nil?
      end
      self
    end

    def row_height(row, height)
      @native.set_row_height(@index, row, coerce_strict_float(height, "row height"))
      self
    end

    def freeze_panes(row, col = 0)
      @native.set_freeze_panes(@index, row, col)
      self
    end

    def autofit(cjk: false, min_width: nil, max_width: nil)
      if cjk || !min_width.nil? || !max_width.nil?
        min_w = min_width.nil? ? nil : coerce_strict_float(min_width, "min_width")
        max_w = max_width.nil? ? nil : coerce_strict_float(max_width, "max_width")
        @native.autofit_cjk(@index, min_w, max_w)
      else
        @native.autofit(@index)
      end
      self
    end

    def add_image(row, col, path_or_bytes, bytes: nil, scale_width: nil, scale_height: nil, alt_text: nil, fit_to_cell: false)
      source, is_bytes = resolve_image_source(path_or_bytes, bytes: bytes)

      options = {}
      options["scale_width"] = coerce_strict_float(scale_width, "scale_width") unless scale_width.nil?
      options["scale_height"] = coerce_strict_float(scale_height, "scale_height") unless scale_height.nil?
      options["alt_text"] = alt_text.to_s unless alt_text.nil?
      options["fit_to_cell"] = true if fit_to_cell
      @native.insert_image(@index, row, col, source, is_bytes, options)
      self
    end

    def add_table(first_row, first_col, last_row, last_col, name: nil, headers: nil, style: nil, total_row: nil, banded_rows: nil, autofilter: nil, header_row: nil)
      if !headers.nil? && !headers.is_a?(Array)
        raise TypeError, "table headers must be an Array"
      end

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
      raise TypeError, "chart :series must be an Array" unless series.is_a?(Array)

      normalized_series = series.map do |entry|
        raise TypeError, "each chart series must be a Hash" unless entry.is_a?(Hash)

        item = {}
        raw_values = entry.key?(:values) ? entry[:values] : entry["values"]
        categories = entry.key?(:categories) ? entry[:categories] : entry["categories"]
        name = entry.key?(:name) ? entry[:name] : entry["name"]
        item["categories"] = categories.to_s unless categories.nil?
        item["name"] = name.to_s unless name.nil?
        item["values"] = raw_values.to_s unless raw_values.nil?
        item
      end
      options = {
        "type" => type.to_s,
        "series" => normalized_series
      }
      options["title"] = title.to_s unless title.nil?
      options["width"] = validate_positive_int(width, "chart :width") unless width.nil?
      options["height"] = validate_positive_int(height, "chart :height") unless height.nil?
      @native.insert_chart(@index, row, col, options)
      self
    end

    def add_conditional_format(first_row, first_col, last_row, last_col, type:, criteria: nil, value: nil, min_value: nil, max_value: nil, formula: nil, style: nil, bar_color: nil, min_color: nil, mid_color: nil, max_color: nil)
      options = { "type" => type.to_s }
      options["criteria"] = criteria.to_s unless criteria.nil?
      options["value"] = value.is_a?(Symbol) ? value.to_s : value unless value.nil?
      options["min_value"] = coerce_strict_float(min_value, "min_value") unless min_value.nil?
      options["max_value"] = coerce_strict_float(max_value, "max_value") unless max_value.nil?
      options["formula"] = formula.to_s unless formula.nil?
      options["bar_color"] = bar_color.to_s unless bar_color.nil?
      options["min_color"] = min_color.to_s unless min_color.nil?
      options["mid_color"] = mid_color.to_s unless mid_color.nil?
      options["max_color"] = max_color.to_s unless max_color.nil?
      options["format_id"] = resolve_style_id(style) unless style.nil?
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

    def hidden(flag = true)
      @native.set_sheet_hidden(@index, !!flag)
      self
    end

    def protect(password: nil)
      if !password.nil? && !password.is_a?(String)
        raise TypeError, "password must be a String or nil"
      end

      @native.protect(@index, password)
      self
    end

    def add_note(row, col, text, author: nil, width: nil, height: nil)
      if !author.nil? && !author.is_a?(String)
        raise TypeError, "author must be a String or nil"
      end

      w = width.nil? ? nil : validate_positive_int(width, "note width")
      h = height.nil? ? nil : validate_positive_int(height, "note height")
      @native.insert_note(@index, row, col, text.to_s, author, w, h)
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
      "#<#{self.class.name} name=#{@name.inspect} rows=#{row_count}>"
    end

    private

    def write_batched(enum, format_id, col_format_ids, col_types = nil)
      batch = []
      enum.each do |item|
        row = block_given? ? yield(item) : item
        raise TypeError, "each row must be an Array" unless row.is_a?(Array)

        batch << (col_types ? coerce_row_values(row, col_types) : row)
        if batch.size >= BATCH_SIZE
          @native.write_rows(@index, row_count, batch, format_id, col_format_ids)
          batch.clear
        end
      end
      unless batch.empty?
        @native.write_rows(@index, row_count, batch, format_id, col_format_ids)
      end
      self
    end

    def normalize_cell_types(types)
      case types
      when nil
        nil
      when Symbol
        validate_cell_type!(types)
        types
      when Array
        types.map do |t|
          next nil if t.nil?

          validate_cell_type!(t)
          t
        end
      else
        raise ArgumentError, "types must be a Symbol, Array of Symbols/nil, or nil, got #{types.inspect}"
      end
    end

    def validate_cell_type!(type)
      unless type.is_a?(Symbol) && VALID_CELL_TYPES.include?(type)
        raise ArgumentError, "invalid cell type #{type.inspect} (expected one of #{VALID_CELL_TYPES.join(", ")})"
      end
    end

    def coerce_row_values(row, col_types)
      raise TypeError, "each row must be an Array" unless row.is_a?(Array)

      if col_types.is_a?(Symbol)
        row.map { |val| coerce_typed_cell(val, col_types) }
      else
        row.each_with_index.map do |val, idx|
          type = col_types[idx]
          type.nil? ? val : coerce_typed_cell(val, type)
        end
      end
    end

    def coerce_typed_cell(val, type)
      return val if type == :auto || val.nil?
      return Cell.new(coerce_typed_cell(val.value, type), style: val.style) if val.is_a?(Cell)
      return val if val.is_a?(Formula) || val.is_a?(Hyperlink) || val.is_a?(RichText)

      case type
      when :string
        val.to_s
      when :integer
        if val.is_a?(Integer)
          val
        elsif val.is_a?(String)
          stripped = val.strip
          return val unless stripped.match?(/\A[+-]?\d+\z/)

          Integer(stripped, 10)
        elsif val.is_a?(Numeric) && !val.is_a?(Complex) && val.finite?
          val.to_i
        else
          val
        end
      when :float
        if val.is_a?(Float)
          val
        elsif val.is_a?(String)
          stripped = val.strip
          return val if stripped.empty?

          begin
            Float(stripped)
          rescue ArgumentError
            val
          end
        elsif val.is_a?(Numeric) && !val.is_a?(Complex)
          val.to_f
        else
          val
        end
      when :boolean
        if val == true || val == false
          val
        elsif val.is_a?(String)
          case val.strip.downcase
          when "true" then true
          when "false" then false
          else val
          end
        else
          val
        end
      else
        val
      end
    end

    def validate_row_batch(rows)
      rows.each do |row|
        raise TypeError, "each row must be an Array" unless row.is_a?(Array)
      end
    end

    def validate_non_negative_int(val, label)
      unless val.is_a?(Integer) && val >= 0
        raise ArgumentError, "#{label} must be an Integer >= 0, got #{val.inspect}"
      end

      val
    end

    def validate_positive_int(val, label)
      unless val.is_a?(Integer) && val > 0
        raise ArgumentError, "#{label} must be an Integer > 0, got #{val.inspect}"
      end

      val
    end

    def coerce_strict_float(val, label)
      if val.is_a?(Numeric) && !val.is_a?(Complex)
        val.to_f
      elsif val.is_a?(String)
        Float(val)
      else
        raise ArgumentError, "#{label} must be a number, got #{val.inspect}"
      end
    rescue ArgumentError
      raise ArgumentError, "#{label} must be a number, got #{val.inspect}"
    end

    def resolve_image_source(path_or_bytes, bytes:)
      Input.ensure_open_stream!(path_or_bytes)

      is_pathname = path_or_bytes.respond_to?(:to_path) && !path_or_bytes.is_a?(String) && !path_or_bytes.respond_to?(:pos)
      is_bytes = if !bytes.nil?
                   !!bytes
                 elsif is_pathname
                   false
                 elsif path_or_bytes.respond_to?(:read)
                   true
                 else
                   image_bytes_string?(path_or_bytes)
                 end

      source = if is_bytes
                 read_image_bytes(path_or_bytes, is_pathname: is_pathname)
               elsif path_or_bytes.respond_to?(:to_path)
                 path_or_bytes.flush if path_or_bytes.respond_to?(:flush)
                 path_or_bytes.to_path.to_s
               else
                 path_or_bytes.to_s
               end

      [source, is_bytes]
    end

    def read_image_bytes(source, is_pathname:)
      if source.respond_to?(:read)
        Input.read_io_bytes(source, error_message: "failed to read image bytes from IO", rewind: true)
      elsif is_pathname
        begin
          File.binread(source.to_path.to_s)
        rescue SystemCallError => error
          raise FileError, "Failed to read image #{source}: #{error.message}"
        end
      else
        source.to_s.b
      end
    end

    def image_bytes_string?(val)
      return false unless val.is_a?(String)

      bin = val.b
      return true if bin.start_with?("\x89PNG\r\n\x1A\n".b, "\xFF\xD8\xFF".b)
      return true if bin.bytesize >= 14 && bin.start_with?("GIF87a".b, "GIF89a".b) && (bin.include?("\x00".b) || bin.end_with?(";".b))
      return true if bin.bytesize >= 26 && bin.start_with?("BM".b) && bin.byteslice(6, 4) == "\x00\x00\x00\x00".b

      false
    end

    def resolve_style_id(style)
      case style
      when nil
        nil
      when Style
        if style.workbook.nil?
          raise ArgumentError, "Oxcel::Style is not bound to an Oxcel::Workbook"
        end
        if !style.workbook.equal?(@workbook)
          raise ArgumentError, "Oxcel::Style belongs to a different Oxcel::Workbook"
        end

        style.id
      when Hash
        symbolized = style.each_with_object({}) do |(k, v), acc|
          unless k.is_a?(Symbol) || k.is_a?(String)
            raise ArgumentError, "style option key must be a Symbol or String, got #{k.inspect}"
          end

          acc[k.to_sym] = v
        end
        @workbook.add_style(**symbolized).id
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
