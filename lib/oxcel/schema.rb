# frozen_string_literal: true

require "bigdecimal"
require "date"
require "time"

module Oxcel
  # Represents a single cell-level validation or coercion error from `Oxcel::Schema.import`.
  class ImportError
    attr_reader :row, :col, :column, :value, :message

    def initialize(row:, col:, column:, value:, message:)
      @row = row
      @col = col
      @column = column
      @value = value
      @message = message.to_s
    end

    # Excel A1 coordinate (e.g. row=14, col=2 => "C14").
    def cell
      return "Row #{@row}" if @col.nil? || @col < 0

      A1.format_cell(@row - 1, @col)
    end

    def to_h
      {
        cell: cell,
        row: @row,
        col: @col,
        column: @column,
        value: @value,
        message: @message
      }
    end

    def ==(other)
      other.is_a?(ImportError) &&
        @row == other.row &&
        @col == other.col &&
        @column == other.column &&
        @value == other.value &&
        @message == other.message
    end
    alias eql? ==

    def hash
      [ImportError, @row, @col, @column, @value, @message].hash
    end

    def to_s
      "#{cell} (#{@column}): #{@message}"
    end

    def inspect
      "#<#{self.class.name} cell=#{cell.inspect} column=#{@column.inspect} message=#{@message.inspect}>"
    end
  end

  # Aggregate result returned by `Oxcel::Schema.import`.
  class ImportResult
    attr_reader :rows, :errors, :total_rows, :header_row_number, :truncated

    def initialize(rows:, errors:, total_rows:, header_row_number: nil, truncated: false)
      @rows = rows
      @errors = errors
      @total_rows = total_rows
      @header_row_number = header_row_number
      @truncated = !!truncated
    end

    def valid?
      @errors.empty?
    end

    def invalid?
      !valid?
    end

    def truncated?
      @truncated
    end

    def valid_count
      @rows.size
    end

    def error_count
      @errors.size
    end

    def summary
      if valid?
        "Valid (#{@rows.size} row(s))"
      else
        suffix = @truncated ? "+" : ""
        "Invalid (#{@errors.size}#{suffix} error(s) across #{@total_rows} row(s))"
      end
    end

    def to_s
      return summary if valid?

      ([summary] + @errors.map { |err| "  #{err}" }).join("\n")
    end

    def inspect
      "#<#{self.class.name} valid=#{valid?} rows=#{@rows.size} errors=#{@errors.size}#{@truncated ? '+' : ''}>"
    end
  end

  # Bidirectional Excel schema DSL:
  # - Generates ready-to-fill `.xlsx` templates (headers, dropdowns, notes, widths, formats)
  # - Streams and validates uploaded spreadsheets with type coercion and A1 cell error reporting
  module Schema
    SUPPORTED_TYPES = %i[string integer float decimal date datetime boolean].freeze
    AUTO_HEADER_SCAN_LIMIT = 15

    TRUE_STRINGS = %w[true 1 yes y on はい ○ ◯].freeze
    FALSE_STRINGS = %w[false 0 no n off いいえ ×].freeze

    ColumnSpec = Struct.new(
      :name,
      :header,
      :aliases,
      :type,
      :required,
      :allowed_values,
      :format,
      :min,
      :max,
      :strip,
      :strip_commas,
      :normalize_zenkaku,
      :default,
      :width,
      :num_format,
      :note,
      :validator,
      keyword_init: true
    )

    class Config
      attr_accessor :columns, :sheet_name, :header_row, :expand_merged,
                    :escape_formulas, :freeze_header, :autofilter

      def initialize
        @columns = []
        @sheet_name = nil
        @header_row = :auto
        @expand_merged = true
        @escape_formulas = true
        @freeze_header = true
        @autofilter = true
      end

      def deep_copy
        copy = dup
        copy.columns = @columns.dup
        copy
      end
    end

    def self.included(base)
      base.extend(ClassMethods)
      base.instance_variable_set(:@_oxcel_schema_config, Config.new)
    end

    module ClassMethods
      def inherited(subclass)
        super
        subclass.instance_variable_set(:@_oxcel_schema_config, _oxcel_schema_config.deep_copy)
      end

      def _oxcel_schema_config
        @_oxcel_schema_config ||= Config.new
      end

      def _oxcel_schema_columns
        _oxcel_schema_config.columns
      end

      def sheet_name(name = nil)
        return _oxcel_schema_config.sheet_name || default_sheet_name if name.nil?

        _oxcel_schema_config.sheet_name = name.to_s
      end

      def header_row(row = nil)
        return _oxcel_schema_config.header_row if row.nil?

        unless row == :auto || (row.is_a?(Integer) && row >= 1)
          raise ArgumentError, "header_row must be :auto or an Integer >= 1"
        end

        _oxcel_schema_config.header_row = row
      end

      def expand_merged(enabled = nil)
        return _oxcel_schema_config.expand_merged if enabled.nil?

        _oxcel_schema_config.expand_merged = !!enabled
      end

      def escape_formulas(enabled = nil)
        return _oxcel_schema_config.escape_formulas if enabled.nil?

        _oxcel_schema_config.escape_formulas = !!enabled
      end

      def freeze_header(enabled = nil)
        return _oxcel_schema_config.freeze_header if enabled.nil?

        _oxcel_schema_config.freeze_header = !!enabled
      end

      def autofilter(enabled = nil)
        return _oxcel_schema_config.autofilter if enabled.nil?

        _oxcel_schema_config.autofilter = !!enabled
      end

      def column(
        name,
        header: nil,
        aliases: [],
        type: :string,
        required: false,
        in: nil,
        format: nil,
        min: nil,
        max: nil,
        strip: true,
        strip_commas: false,
        normalize_zenkaku: false,
        default: nil,
        width: nil,
        num_format: nil,
        note: nil,
        validate: nil
      )
        raise ArgumentError, "column name cannot be nil" if name.nil?

        col_type = type.to_sym
        unless SUPPORTED_TYPES.include?(col_type)
          raise ArgumentError, "unsupported column type: #{type.inspect} (expected #{SUPPORTED_TYPES.join(', ')})"
        end

        allowed = binding.local_variable_get(:in)
        _oxcel_schema_config.columns << ColumnSpec.new(
          name: name.to_sym,
          header: (header || name.to_s).to_s,
          aliases: Array(aliases).map(&:to_s),
          type: col_type,
          required: !!required,
          allowed_values: allowed&.map(&:to_s),
          format: format,
          min: min,
          max: max,
          strip: !!strip,
          strip_commas: !!strip_commas,
          normalize_zenkaku: !!normalize_zenkaku,
          default: default,
          width: width,
          num_format: num_format,
          note: note&.to_s,
          validator: validate
        )
      end

      def write_template(path, sample_rows: [], dropdown_rows: 500)
        Oxcel.write(path, constant_memory: false, escape_formulas: _oxcel_schema_config.escape_formulas) do |workbook|
          build_template_sheet(workbook, sample_rows: sample_rows, dropdown_rows: dropdown_rows)
        end
        path
      end

      def template_bytes(sample_rows: [], dropdown_rows: 500)
        Oxcel.to_bytes(constant_memory: false, escape_formulas: _oxcel_schema_config.escape_formulas) do |workbook|
          build_template_sheet(workbook, sample_rows: sample_rows, dropdown_rows: dropdown_rows)
        end
      end

      def import(path_or_io, sheet: nil, format: nil, password: nil, max_errors: 100)
        rows = []
        errors = []
        total_rows = 0
        truncated = false
        limit = max_errors && max_errors > 0 ? max_errors : nil

        header_line = stream_import(path_or_io, sheet: sheet, format: format, password: password) do |record, row_errors, _line, is_header_error|
          total_rows += 1 unless is_header_error
          if row_errors.empty?
            rows << record
          else
            row_errors.each do |err|
              if limit && errors.size >= limit
                truncated = true
                break
              end
              errors << err
            end
          end
          break if truncated
        end

        ImportResult.new(
          rows: rows,
          errors: errors,
          total_rows: total_rows,
          header_row_number: header_line,
          truncated: truncated
        )
      end

      def each_valid_row(path_or_io, sheet: nil, format: nil, password: nil, on_error: nil)
        unless block_given?
          return enum_for(:each_valid_row, path_or_io, sheet: sheet, format: format, password: password, on_error: on_error)
        end

        stream_import(path_or_io, sheet: sheet, format: format, password: password) do |record, row_errors, line_number, _is_header_error|
          if row_errors.empty?
            yield record, line_number
          elsif on_error.respond_to?(:call)
            on_error.call(row_errors, line_number)
          end
        end
        nil
      end

      private

      def default_sheet_name
        raw = name ? name.split("::").last : "Sheet1"
        raw.slice(0, 31)
      end

      def build_template_sheet(workbook, sample_rows:, dropdown_rows:)
        cfg = _oxcel_schema_config
        cols = cfg.columns

        required_header_style = workbook.add_style(
          bold: true,
          bg_color: "#1F4E78",
          font_color: "#FFFFFF",
          align: :center,
          valign: :vcenter
        )
        optional_header_style = workbook.add_style(
          bold: true,
          bg_color: "#4A6572",
          font_color: "#FFFFFF",
          align: :center,
          valign: :vcenter
        )

        header_styles = cols.map { |col| col.required ? required_header_style : optional_header_style }
        data_styles = cols.map { |col| col.num_format ? workbook.add_style(num_format: col.num_format) : nil }
        list_sheet_name = sheet_name == "_oxcel_lists" ? "_oxcel_dropdown_lists" : "_oxcel_lists"
        long_lists = []

        workbook.add_sheet(sheet_name, constant_memory: false) do |sheet|
          sheet.row_height(0, 24)
          sheet.add_row(cols.map(&:header), styles: header_styles)
          sheet.freeze_panes(1, 0) if cfg.freeze_header

          cols.each_with_index do |col, col_idx|
            sheet.column_width(col_idx, col.width) if col.width

            note_text = build_column_note(col)
            sheet.add_note(0, col_idx, note_text, width: 200, height: 90) if note_text

            if col.allowed_values && !col.allowed_values.empty? && dropdown_rows > 0
              dropdown_source = if col.allowed_values.join(",").bytesize <= 255
                                  col.allowed_values
                                else
                                  list_col_letter = A1.col_to_letters(long_lists.size)
                                  long_lists << col.allowed_values
                                  Oxcel.formula("='#{list_sheet_name}'!$#{list_col_letter}$1:$#{list_col_letter}$#{col.allowed_values.size}")
                                end
              sheet.add_dropdown(
                1, col_idx, dropdown_rows, col_idx,
                dropdown_source,
                input_title: truncate_excel_text(col.header, 32),
                input_message: truncate_excel_text(
                  "Select one of: #{col.allowed_values.first(5).join(', ')}#{col.allowed_values.size > 5 ? ', ...' : ''}",
                  255
                )
              )
            end
          end

          sample_rows.each do |sample|
            values = if sample.is_a?(Hash)
                       cols.map { |col| sample.key?(col.name) ? sample[col.name] : sample[col.name.to_s] }
                     else
                       Array(sample)
                     end
            sheet.add_row(values, styles: data_styles)
          end

          if cfg.autofilter && !cols.empty?
            last_row = [sheet.row_count - 1, 0].max
            sheet.autofilter(0, 0, last_row, cols.size - 1)
          end
        end

        unless long_lists.empty?
          list_sheet = workbook.add_sheet(list_sheet_name, constant_memory: false) do |hidden|
            long_lists.each_with_index do |values, list_col_idx|
              values.each_with_index do |val, row_idx|
                hidden.write_cell(row_idx, list_col_idx, val)
              end
            end
          end
          workbook.instance_variable_get(:@native).set_sheet_hidden(list_sheet.instance_variable_get(:@index), true)
        end
      end

      def truncate_excel_text(str, max_len)
        s = str.to_s
        return s if s.length <= max_len
        return s.slice(0, max_len) if max_len <= 3

        "#{s.slice(0, max_len - 3)}..."
      end

      def build_column_note(col)
        parts = []
        parts << col.note if col.note && !col.note.empty?
        parts << "Required" if col.required
        parts << "Type: #{col.type}" unless col.type == :string
        parts << "Allowed: #{col.allowed_values.join(', ')}" if col.allowed_values && !col.allowed_values.empty?
        parts << "Range: #{col.min ? format_bound(col.min) : ''}..#{col.max ? format_bound(col.max) : ''}" if col.min || col.max
        parts.empty? ? nil : parts.join("\n")
      end

      def stream_import(path_or_io, sheet:, format:, password: nil)
        cfg = _oxcel_schema_config
        cols = cfg.columns

        Oxcel.open(path_or_io, format: format, password: password) do |reader|
          target_sheet = sheet
          if target_sheet.nil? && cfg.sheet_name && reader.sheet_names.include?(cfg.sheet_name)
            target_sheet = cfg.sheet_name
          end

          header_line, col_map = locate_headers(reader, target_sheet, cfg, cols)
          missing_required = cols.select { |col| col.required && !col_map.key?(col.name) }
          unless missing_required.empty?
            missing_errors = missing_required.map do |col|
              ImportError.new(
                row: header_line || 1,
                col: -1,
                column: col.name,
                value: nil,
                message: "required header #{col.header.inspect} not found"
              )
            end
            yield({}, missing_errors, header_line || 1, true)
            return header_line
          end

          return header_line if header_line.nil?

          preserve_whitespace = cols.any? { |col| !col.strip }
          line_num = 0
          reader.each_row(
            target_sheet,
            coerce_integers: true,
            skip_empty: false,
            expand_merged: cfg.expand_merged,
            preserve_leading_empty: true
          ) do |raw_row|
            line_num += 1
            next if line_num <= header_line
            if preserve_whitespace
              next if raw_row.all? { |cell| cell.nil? || cell == "" }
            else
              next if raw_row.all? { |cell| cell.nil? || (cell.is_a?(String) && strip_whitespace(cell).empty?) }
            end

            record, row_errors = parse_and_validate_row(raw_row, line_num, cols, col_map)
            yield record, row_errors, line_num, false
          end

          header_line
        end
      end

      def locate_headers(reader, target_sheet, cfg, cols)
        if cfg.header_row.is_a?(Integer)
          target_line = cfg.header_row
          line_num = 0
          reader.each_row(
            target_sheet,
            coerce_integers: true,
            skip_empty: false,
            expand_merged: cfg.expand_merged,
            preserve_leading_empty: true
          ) do |raw_row|
            line_num += 1
            next if line_num < target_line

            return [target_line, match_header_row(raw_row, cols)]
          end
          return [nil, {}]
        end

        best_line = nil
        best_map = {}
        line_num = 0
        reader.each_row(
          target_sheet,
          coerce_integers: true,
          skip_empty: false,
          expand_merged: cfg.expand_merged,
          preserve_leading_empty: true
        ) do |raw_row|
          line_num += 1
          break if line_num > AUTO_HEADER_SCAN_LIMIT

          matched = match_header_row(raw_row, cols)
          if matched.size > best_map.size
            best_line = line_num
            best_map = matched
            break if best_map.size == cols.size
          end
        end

        [best_line, best_map]
      end

      def match_header_row(raw_row, cols)
        exact_cells = raw_row.map { |cell| normalize_header_exact(cell) }
        loose_cells = raw_row.map { |cell| normalize_header_loose(cell) }
        col_map = {}
        used_indices = {}

        cols.each do |col|
          candidates = ([col.header, col.name.to_s] + col.aliases).map { |label| normalize_header_exact(label) }.uniq
          idx = exact_cells.each_index.find do |i|
            !used_indices[i] && !exact_cells[i].empty? && candidates.include?(exact_cells[i])
          end
          unless idx.nil?
            col_map[col.name] = idx
            used_indices[idx] = true
          end
        end

        cols.each do |col|
          next if col_map.key?(col.name)

          candidates = ([col.header, col.name.to_s] + col.aliases).map { |label| normalize_header_loose(label) }.uniq
          idx = loose_cells.each_index.find do |i|
            !used_indices[i] && !loose_cells[i].empty? && candidates.include?(loose_cells[i])
          end
          unless idx.nil?
            col_map[col.name] = idx
            used_indices[idx] = true
          end
        end

        col_map
      end

      def normalize_header_exact(val)
        return "" if val.nil?

        val.to_s.tr("　", " ").gsub(/[\r\n]+/, " ").gsub(/\s+/, " ").strip.downcase
      end

      def normalize_header_loose(val)
        text = normalize_header_exact(val)
        return "" if text.empty?

        text.sub(/\s*[（(][^）)]*[）)]\s*\z/, "").strip
      end

      def parse_and_validate_row(raw_row, line_num, cols, col_map)
        record = {}
        row_errors = []

        cols.each do |col|
          col_idx = col_map[col.name]
          raw_val = col_idx.nil? ? nil : raw_row[col_idx]

          if raw_val.is_a?(CellError)
            row_errors << ImportError.new(
              row: line_num,
              col: col_idx || -1,
              column: col.name,
              value: raw_val,
              message: "cell contains Excel formula error #{raw_val.code}"
            )
            next
          end

          coerced, err_msg = coerce_value(raw_val, col)
          if err_msg
            row_errors << ImportError.new(
              row: line_num,
              col: col_idx || -1,
              column: col.name,
              value: raw_val,
              message: err_msg
            )
            next
          end

          if coerced.nil?
            if col.required
              row_errors << ImportError.new(
                row: line_num,
                col: col_idx || -1,
                column: col.name,
                value: raw_val,
                message: "is required"
              )
              next
            end
            coerced = col.default.respond_to?(:call) ? col.default.call : col.default
          end

          record[col.name] = coerced
        end

        cols.each do |col|
          next unless record.key?(col.name)

          val = record[col.name]
          next if val.nil?

          col_idx = col_map[col.name] || -1
          validate_constraints(val, col, record).each do |msg|
            row_errors << ImportError.new(
              row: line_num,
              col: col_idx,
              column: col.name,
              value: val,
              message: msg
            )
          end
        end

        [record, row_errors]
      end

      def coerce_value(raw_val, col)
        return [nil, nil] if raw_val.nil?

        val = raw_val
        if val.is_a?(String)
          val = to_hankaku(val) if col.normalize_zenkaku
          val = strip_whitespace(val) if col.strip
          return [nil, nil] if val.empty?
        end

        case col.type
        when :string
          [val.to_s, nil]
        when :integer
          coerce_integer(val, col)
        when :float
          coerce_float(val, col)
        when :decimal
          coerce_decimal(val, col)
        when :date
          coerce_date(val)
        when :datetime
          coerce_datetime(val)
        when :boolean
          coerce_boolean(val)
        end
      end

      def strip_whitespace(str)
        str.gsub(/\A[\s\u3000]+|[\s\u3000]+\z/, "")
      end

      def clean_numeric_string(str, col)
        cleaned = strip_whitespace(str)
        if col.strip_commas
          cleaned = strip_whitespace(cleaned.gsub(/[,¥￥$＄€£]/, ""))
        end
        cleaned
      end

      def coerce_integer(val, col)
        return [val, nil] if val.is_a?(Integer)
        return [val.to_i, nil] if val.is_a?(Float) && val.finite? && val.modulo(1).zero?

        cleaned = clean_numeric_string(val.to_s, col)
        [Integer(cleaned, 10), nil]
      rescue ArgumentError
        [nil, "must be an integer"]
      end

      def coerce_float(val, col)
        if val.is_a?(Numeric)
          num = val.to_f
          return num.finite? ? [num, nil] : [nil, "must be a number"]
        end

        cleaned = clean_numeric_string(val.to_s, col)
        num = Float(cleaned)
        num.finite? ? [num, nil] : [nil, "must be a number"]
      rescue ArgumentError
        [nil, "must be a number"]
      end

      def coerce_decimal(val, col)
        if val.is_a?(Numeric)
          dec = BigDecimal(val.to_s)
          return dec.finite? ? [dec, nil] : [nil, "must be a decimal number"]
        end

        cleaned = clean_numeric_string(val.to_s, col)
        dec = BigDecimal(cleaned)
        dec.finite? ? [dec, nil] : [nil, "must be a decimal number"]
      rescue ArgumentError
        [nil, "must be a decimal number"]
      end

      def coerce_date(val)
        return [val, nil] if val.is_a?(Date) && !val.is_a?(DateTime)
        return [val.to_date, nil] if val.respond_to?(:to_date)

        str = strip_whitespace(val.to_s)
        if (match = /\A(\d{4})年(\d{1,2})月(\d{1,2})日\z/.match(str))
          return [Date.new(match[1].to_i, match[2].to_i, match[3].to_i), nil]
        end
        return [nil, "must be a valid date"] if /\A[+-]?\d+\z/.match?(str) && str.length != 8

        [Date.parse(str), nil]
      rescue Date::Error, ArgumentError
        [nil, "must be a valid date"]
      end

      def coerce_datetime(val)
        return [val, nil] if val.is_a?(Time)
        return [val.to_time, nil] if val.respond_to?(:to_time)

        str = strip_whitespace(val.to_s)
        if (match = /\A(\d{4})年(\d{1,2})月(\d{1,2})日(?:\s+(\d{1,2}):(\d{1,2})(?::(\d{1,2}))?)?\z/.match(str))
          return [
            Time.new(
              match[1].to_i,
              match[2].to_i,
              match[3].to_i,
              match[4].to_i,
              match[5].to_i,
              match[6].to_i
            ),
            nil
          ]
        end
        return [nil, "must be a valid datetime"] if /\A[+-]?\d+\z/.match?(str) && str.length != 8

        [Time.parse(str), nil]
      rescue ArgumentError
        [nil, "must be a valid datetime"]
      end

      def coerce_boolean(val)
        return [val, nil] if val == true || val == false

        token = val.to_s.strip.downcase
        return [true, nil] if TRUE_STRINGS.include?(token)
        return [false, nil] if FALSE_STRINGS.include?(token)

        [nil, "must be a boolean"]
      end

      def validate_constraints(val, col, record)
        messages = []
        if col.allowed_values && !col.allowed_values.include?(val.to_s)
          messages << "must be one of: #{col.allowed_values.join(', ')}"
        end
        if col.format && !col.format.match?(val.to_s)
          messages << "does not match expected format #{col.format.inspect}"
        end
        if col.min
          min_bound = normalize_bound(col.min, val)
          messages << "must be >= #{format_bound(col.min)}" if val < min_bound
        end
        if col.max
          max_bound = normalize_bound(col.max, val)
          messages << "must be <= #{format_bound(col.max)}" if val > max_bound
        end
        if col.validator.respond_to?(:call)
          custom = col.validator.arity == 1 ? col.validator.call(val) : col.validator.call(val, record)
          if custom.is_a?(String)
            messages << custom
          elsif custom == false
            messages << "is invalid"
          end
        end
        messages
      end

      def normalize_bound(bound, val)
        if val.is_a?(Date) && !val.is_a?(DateTime) && bound.respond_to?(:to_date) && !bound.is_a?(Date)
          bound.to_date
        elsif val.is_a?(Time) && bound.is_a?(Date) && bound.respond_to?(:to_time)
          bound.to_time
        else
          bound
        end
      end

      def format_bound(bound)
        bound.is_a?(BigDecimal) ? bound.to_s("F") : bound.to_s
      end

      def to_hankaku(str)
        str.tr(
          "０-９Ａ-Ｚａ-ｚ　，．＋－−／：＿＠￥＄",
          "0-9A-Za-z ,.+--/:_@¥$"
        )
      end
    end
  end
end
