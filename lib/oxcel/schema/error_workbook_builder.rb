# frozen_string_literal: true

module Oxcel
  module Schema
    module ErrorWorkbookBuilder
      MAX_SHEET_NAME_LENGTH = 31
      INVALID_SHEET_CHARS = /[\[\]:*\/?\\]/.freeze

      module_function

      def build_bytes(result, summary_sheet: "_Errors", locale: nil, escape_formulas: true)
        Oxcel.to_bytes(constant_memory: false, escape_formulas: escape_formulas) do |workbook|
          populate(workbook, result, summary_sheet: summary_sheet, locale: locale)
        end
      end

      def write(result, path, summary_sheet: "_Errors", locale: nil, escape_formulas: true)
        Oxcel.write(path, constant_memory: false, escape_formulas: escape_formulas) do |workbook|
          populate(workbook, result, summary_sheet: summary_sheet, locale: locale)
        end
        path
      end

      def populate(workbook, result, summary_sheet:, locale:)
        effective_locale = locale.nil? ? result.locale : Messages.normalize_locale(locale)
        data_sheet_name = sanitize_sheet_name(result.sheet_name || "Data", fallback: "Data")
        errors_sheet_name = sanitize_sheet_name(summary_sheet, fallback: "_Errors")
        if data_sheet_name.casecmp?(errors_sheet_name)
          errors_sheet_name = data_sheet_name.casecmp?("_Oxcel_Errors") ? "_Errors_Summary" : "_Oxcel_Errors"
        end

        header_style = workbook.add_style(
          bold: true,
          bg_color: "#1F4E78",
          font_color: "#FFFFFF"
        )
        error_cell_style = workbook.add_style(
          bg_color: "#FFC7CE",
          font_color: "#9C0006",
          border: :thin,
          border_color: "#9C0006"
        )
        error_header_style = workbook.add_style(
          bold: true,
          bg_color: "#9C0006",
          font_color: "#FFFFFF"
        )
        link_style = workbook.add_style(
          font_color: "#0563C1",
          underline: true
        )

        cell_issues = group_cell_issues(result.errors)

        workbook.add_sheet(data_sheet_name, constant_memory: false) do |sheet|
          write_data_sheet(
            sheet,
            result: result,
            cell_issues: cell_issues,
            header_style: header_style,
            error_cell_style: error_cell_style,
            locale: effective_locale
          )
        end

        workbook.add_sheet(errors_sheet_name, constant_memory: false) do |sheet|
          write_errors_sheet(
            sheet,
            result: result,
            data_sheet_name: data_sheet_name,
            error_header_style: error_header_style,
            link_style: link_style,
            locale: effective_locale
          )
        end
      end

      def write_data_sheet(sheet, result:, cell_issues:, header_style:, error_cell_style:, locale:)
        header_idx = result.header_row_number ? result.header_row_number - 1 : nil
        written_coords = {}

        if result.source_rows && !result.source_rows.empty?
          result.source_rows.each_with_index do |raw_row, row_idx|
            is_header = header_idx && row_idx == header_idx
            raw_row.each_with_index do |raw_val, col_idx|
              key = [row_idx, col_idx]
              has_err = cell_issues.key?(key)
              next if raw_val.nil? && !has_err && !is_header

              val = sanitize_cell_value(raw_val)
              val = "" if val.nil? && has_err
              style = if has_err
                        error_cell_style
                      elsif is_header
                        header_style
                      end
              sheet.write_cell(row_idx, col_idx, val, style: style)
              written_coords[key] = true
            end
          end
        end

        cell_issues.each do |(row_idx, col_idx), issues|
          unless written_coords[[row_idx, col_idx]]
            fallback_val = sanitize_cell_value(issues.first.value)
            sheet.write_cell(row_idx, col_idx, fallback_val.nil? ? "" : fallback_val, style: error_cell_style)
          end

          messages = issues.map { |issue| issue.format_message(locale: locale) }
          note_text = messages.join("\n")
          height = [60 + (messages.size - 1) * 20, 240].min
          sheet.add_note(row_idx, col_idx, note_text, author: "Oxcel", width: 240, height: height)
        end

        sheet.freeze_panes(header_idx + 1, 0) if header_idx && header_idx >= 0
        sheet.autofit(cjk: true)
      end
      private_class_method :write_data_sheet

      def write_errors_sheet(sheet, result:, data_sheet_name:, error_header_style:, link_style:, locale:)
        headers = Messages.error_sheet_headers(locale: locale)
        sheet.add_row(headers, style: error_header_style)
        sheet.row_height(0, 22)

        result.errors.each do |issue|
          cell_val = if issue.col && issue.col >= 0
                       Oxcel.cell(
                         hyperlink_formula(data_sheet_name, issue.cell_ref),
                         style: link_style
                       )
                     else
                       issue.cell_ref
                     end
          val_str = format_issue_value(issue.value)
          sheet.add_row([
                          cell_val,
                          issue.row_number,
                          issue.column.to_s,
                          issue.code ? issue.code.to_s : "",
                          val_str,
                          issue.format_message(locale: locale)
                        ])
        end

        sheet.freeze_panes(1, 0)
        last_row = [sheet.row_count - 1, 0].max
        sheet.autofilter(0, 0, last_row, headers.size - 1)
        sheet.autofit(cjk: true)
      end
      private_class_method :write_errors_sheet

      def group_cell_issues(errors)
        grouped = {}
        errors.each do |issue|
          next if issue.col.nil? || issue.col < 0 || issue.row.nil? || issue.row < 0

          key = [issue.row, issue.col]
          (grouped[key] ||= []) << issue
        end
        grouped
      end
      private_class_method :group_cell_issues

      def hyperlink_formula(sheet_name, cell_ref)
        escaped_sheet = sheet_name.gsub("'", "''")
        target = "#'#{escaped_sheet}'!#{cell_ref}"
        escaped_target = target.gsub('"', '""')
        escaped_label = cell_ref.gsub('"', '""')
        Oxcel.formula("=HYPERLINK(\"#{escaped_target}\",\"#{escaped_label}\")")
      end
      private_class_method :hyperlink_formula

      def sanitize_cell_value(val)
        val.is_a?(ErrorValue) ? val.code : val
      end
      private_class_method :sanitize_cell_value

      def format_issue_value(val)
        return "" if val.nil?
        return val.code if val.is_a?(ErrorValue)
        return val.to_s("F") if defined?(BigDecimal) && val.is_a?(BigDecimal)

        val.to_s
      end
      private_class_method :format_issue_value

      def sanitize_sheet_name(name, fallback:)
        cleaned = name.to_s.gsub(INVALID_SHEET_CHARS, "_").strip
        cleaned = cleaned.sub(/\A'+/, "").sub(/'+\z/, "")
        cleaned = fallback if cleaned.empty?
        cleaned.slice(0, MAX_SHEET_NAME_LENGTH)
      end
      private_class_method :sanitize_sheet_name
    end
    private_constant :ErrorWorkbookBuilder
  end
end
