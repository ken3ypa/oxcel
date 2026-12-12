# frozen_string_literal: true

module Oxcel
  module Schema
    module TemplateBuilder
      MAX_INLINE_LIST_BYTES = 255
      MAX_CELL_TEXT_LENGTH = 32_767
      MAX_INPUT_TITLE_LENGTH = 32
      MAX_INPUT_MESSAGE_LENGTH = 255

      module_function

      def build(workbook, config:, sheet_name:, sample_rows:, dropdown_rows:)
        columns = config.columns
        dropdown_count = validate_dropdown_rows!(dropdown_rows)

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

        header_styles = columns.map { |col| col.required ? required_header_style : optional_header_style }
        data_styles = columns.map { |col| col.num_format ? workbook.add_style(num_format: col.num_format) : nil }
        header_idx = config.header_row.is_a?(Integer) ? config.header_row - 1 : 0
        list_sheet_name = sheet_name.casecmp?("_oxcel_lists") ? "_oxcel_dropdown_lists" : "_oxcel_lists"
        long_lists = []

        workbook.add_sheet(sheet_name, constant_memory: false) do |sheet|
          header_idx.times { sheet.add_row([]) }
          sheet.row_height(header_idx, 24)
          sheet.add_row(columns.map(&:header), styles: header_styles)
          sheet.freeze_panes(header_idx + 1, 0) if config.freeze_header

          columns.each_with_index do |col, col_idx|
            sheet.column_width(col_idx, col.width) if col.width
            sheet.column_style(col_idx, data_styles[col_idx]) if data_styles[col_idx]

            note_text = build_column_note(col)
            sheet.add_note(header_idx, col_idx, note_text, width: 200, height: 90) if note_text

            add_column_dropdown(sheet, col, col_idx, header_idx, dropdown_count, list_sheet_name, long_lists)
          end

          sample_rows.each do |sample|
            values = if sample.is_a?(Hash)
                       columns.map { |col| coerce_sample_value(sample.key?(col.name) ? sample[col.name] : sample[col.name.to_s], col) }
                     else
                       Array(sample).each_with_index.map do |val, idx|
                         col = columns[idx]
                         col ? coerce_sample_value(val, col) : val
                       end
                     end
            sheet.add_row(values, styles: data_styles)
          end

          if config.autofilter && !columns.empty?
            last_row = [sheet.row_count - 1, header_idx].max
            sheet.autofilter(header_idx, 0, last_row, columns.size - 1)
          end
        end

        write_hidden_dropdown_sheet(workbook, list_sheet_name, long_lists) unless long_lists.empty?
      end

      def validate_dropdown_rows!(dropdown_rows)
        unless dropdown_rows.nil? || dropdown_rows.is_a?(Integer)
          raise ArgumentError, "dropdown_rows must be an Integer or nil, got #{dropdown_rows.inspect}"
        end

        count = dropdown_rows || 0
        if count < 0 || count > A1::MAX_ROW_INDEX
          raise ArgumentError, "dropdown_rows must be in 0..#{A1::MAX_ROW_INDEX}, got #{dropdown_rows.inspect}"
        end

        count
      end
      private_class_method :validate_dropdown_rows!

      def add_column_dropdown(sheet, col, col_idx, header_idx, dropdown_count, list_sheet_name, long_lists)
        labels = col.display_values
        return unless labels && !labels.empty? && dropdown_count > 0

        needs_hidden_list = labels.join(",").bytesize > MAX_INLINE_LIST_BYTES ||
                            labels.any? { |val| val.include?(",") || val.include?('"') }
        dropdown_source = if !needs_hidden_list
                            labels
                          else
                            list_col_letter = A1.col_to_letters(long_lists.size)
                            long_lists << labels
                            Oxcel.formula("='#{list_sheet_name}'!$#{list_col_letter}$1:$#{list_col_letter}$#{labels.size}")
                          end
        dropdown_start = header_idx + 1
        dropdown_end = [header_idx + dropdown_count, A1::MAX_ROW_INDEX].min
        return if dropdown_start > dropdown_end

        sheet.add_dropdown(
          dropdown_start, col_idx, dropdown_end, col_idx,
          dropdown_source,
          input_title: truncate_excel_text(col.header, MAX_INPUT_TITLE_LENGTH),
          input_message: truncate_excel_text(
            "Select one of: #{labels.first(5).join(', ')}#{labels.size > 5 ? ', ...' : ''}",
            MAX_INPUT_MESSAGE_LENGTH
          )
        )
      end
      private_class_method :add_column_dropdown

      def write_hidden_dropdown_sheet(workbook, list_sheet_name, long_lists)
        workbook.with_escape_formulas(false) do
          workbook.add_sheet(list_sheet_name, constant_memory: false, hidden: true) do |hidden|
            long_lists.each_with_index do |values, list_col_idx|
              values.each_with_index do |val, row_idx|
                hidden.write_cell(row_idx, list_col_idx, val)
              end
            end
          end
        end
      end
      private_class_method :write_hidden_dropdown_sheet

      def truncate_excel_text(str, max_units)
        text = str.to_s
        total = 0
        text.each_char { |ch| total += ch.ord > 0xFFFF ? 2 : 1 }
        return text if total <= max_units

        limit = max_units <= 3 ? max_units : max_units - 3
        out = +""
        used = 0
        text.each_char do |ch|
          weight = ch.ord > 0xFFFF ? 2 : 1
          break if used + weight > limit

          out << ch
          used += weight
        end
        max_units <= 3 ? out : "#{out}..."
      end
      private_class_method :truncate_excel_text

      def build_column_note(col)
        parts = []
        parts << col.note if col.note && !col.note.empty?
        parts << "Required" if col.required
        parts << "Unique" if col.unique
        parts << "Type: #{col.type}" unless col.type == :string
        if col.display_values && !col.display_values.empty?
          preview = col.display_values.first(10).join(", ")
          suffix = col.display_values.size > 10 ? ", ... (#{col.display_values.size} total)" : ""
          parts << "Allowed: #{preview}#{suffix}"
        end
        if col.min || col.max
          min_str = col.min ? Coercer.stringify_value(col.min) : ""
          max_str = col.max ? Coercer.stringify_value(col.max) : ""
          parts << "Range: #{min_str}..#{max_str}"
        end
        parts.empty? ? nil : truncate_excel_text(parts.join("\n"), MAX_CELL_TEXT_LENGTH)
      end
      private_class_method :build_column_note

      def coerce_sample_value(raw, col)
        return raw unless raw.is_a?(String)
        return raw if col.type == :string || col.type == :boolean

        coerced, err = Coercer.coerce_value(raw, col)
        err || coerced.nil? ? raw : coerced
      end
      private_class_method :coerce_sample_value
    end
    private_constant :TemplateBuilder
  end
end
