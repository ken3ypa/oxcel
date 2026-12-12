# frozen_string_literal: true

module Oxcel
  module Diff
    module XlsxExporter
      MAX_SHEET_NAME_LENGTH = 31
      INVALID_SHEET_CHARS = /[\[\]:*\/?\\]/.freeze

      module_function

      def build_bytes(result, summary_sheet: "Diff Summary", escape_formulas: true)
        Oxcel.to_bytes(constant_memory: false, escape_formulas: escape_formulas) do |workbook|
          populate(workbook, result, summary_sheet: summary_sheet)
        end
      end

      def write(result, path, summary_sheet: "Diff Summary", escape_formulas: true)
        Oxcel.write(path, constant_memory: false, escape_formulas: escape_formulas) do |workbook|
          populate(workbook, result, summary_sheet: summary_sheet)
        end
        path
      end

      def populate(workbook, result, summary_sheet:)
        summary_name = sanitize_sheet_name(summary_sheet, fallback: "Diff Summary")
        styles = build_styles(workbook)
        diff_sheets = collect_diff_sheets(result)
        sheet_tab_map = allocate_sheet_tabs(diff_sheets, summary_name)

        workbook.add_sheet(summary_name, constant_memory: false) do |sheet|
          write_summary_sheet(sheet, result, styles, sheet_tab_map)
        end

        diff_sheets.each do |orig_sheet_name|
          tab_name = sheet_tab_map[orig_sheet_name]
          cell_diffs = result.differences.select { |d| d.sheet == orig_sheet_name }
          formula_diffs = result.formula_differences.select { |d| d.sheet == orig_sheet_name }
          workbook.add_sheet(tab_name, constant_memory: false) do |sheet|
            write_visual_diff_sheet(sheet, cell_diffs, formula_diffs, styles)
          end
        end
      end

      def build_styles(workbook)
        {
          header: workbook.add_style(bold: true, bg_color: "#1F4E78", font_color: "#FFFFFF"),
          section: workbook.add_style(bold: true, bg_color: "#D9E1F2", font_color: "#1F4E78"),
          label: workbook.add_style(bold: true, bg_color: "#F2F2F2"),
          identical: workbook.add_style(bold: true, bg_color: "#C6EFCE", font_color: "#006100"),
          different: workbook.add_style(bold: true, bg_color: "#FFC7CE", font_color: "#9C0006"),
          added: workbook.add_style(bg_color: "#C6EFCE", font_color: "#006100", border: :thin, border_color: "#006100"),
          removed: workbook.add_style(bg_color: "#FFC7CE", font_color: "#9C0006", border: :thin, border_color: "#9C0006"),
          modified: workbook.add_style(bg_color: "#FFEB9C", font_color: "#9C6500", border: :thin, border_color: "#9C6500"),
          formula: workbook.add_style(bg_color: "#D9E1F2", font_color: "#1F4E78", border: :thin, border_color: "#1F4E78"),
          link: workbook.add_style(font_color: "#0563C1", underline: true)
        }
      end
      private_class_method :build_styles

      def write_summary_sheet(sheet, result, styles, sheet_tab_map)
        sheet.add_row(%w[Metric Value], style: styles[:header])
        sheet.row_height(0, 22)

        status_text = result.identical? ? "Identical" : "Different"
        status_style = result.identical? ? styles[:identical] : styles[:different]
        sheet.add_row(["Status", Oxcel.cell(status_text, style: status_style)], styles: [styles[:label], nil])
        sheet.add_row(["Summary", result.summary], styles: [styles[:label], nil])
        sheet.add_row(["Left Sheets", result.left_sheets.join(", ")], styles: [styles[:label], nil])
        sheet.add_row(["Right Sheets", result.right_sheets.join(", ")], styles: [styles[:label], nil])
        cell_count = result.truncated? ? "#{result.differences.size}+ (truncated)" : result.differences.size
        sheet.add_row(["Cell Differences", cell_count], styles: [styles[:label], nil])
        sheet.add_row(["Formula Differences", result.formula_differences.size], styles: [styles[:label], nil])
        sheet.add_row(["Merged Differences", result.merged_differences.size], styles: [styles[:label], nil])

        unless result.differences.empty?
          sheet.add_row([])
          sheet.add_row(%w[Sheet Cell Row Col Change Left Right], style: styles[:header])
          result.differences.each do |diff|
            kind = classify_change(diff)
            row_style = styles[kind]
            tab_name = sheet_tab_map[diff.sheet]
            cell_link = Oxcel.cell(hyperlink_formula(tab_name, diff.cell_ref), style: styles[:link])
            sheet.add_row(
              [
                diff.sheet,
                cell_link,
                diff.row + 1,
                diff.col + 1,
                kind.to_s.capitalize,
                format_val(diff.left),
                format_val(diff.right)
              ],
              styles: [row_style, nil, row_style, row_style, row_style, row_style, row_style]
            )
          end
        end

        unless result.formula_differences.empty?
          sheet.add_row([])
          sheet.add_row(["Sheet", "Cell", "Row", "Col", "Left Formula", "Right Formula"], style: styles[:section])
          result.formula_differences.each do |diff|
            tab_name = sheet_tab_map[diff.sheet]
            cell_link = Oxcel.cell(hyperlink_formula(tab_name, diff.cell_ref), style: styles[:link])
            sheet.add_row(
              [
                diff.sheet,
                cell_link,
                diff.row + 1,
                diff.col + 1,
                format_val(diff.left),
                format_val(diff.right)
              ],
              styles: [styles[:formula], nil, styles[:formula], styles[:formula], styles[:formula], styles[:formula]]
            )
          end
        end

        unless result.merged_differences.empty?
          sheet.add_row([])
          sheet.add_row(["Sheet", "Left Merged Ranges", "Right Merged Ranges"], style: styles[:section])
          result.merged_differences.each do |sheet_name, pair|
            sheet.add_row([
                            sheet_name,
                            Array(pair[:left]).join(", "),
                            Array(pair[:right]).join(", ")
                          ])
          end
        end

        sheet.freeze_panes(1, 0)
        sheet.autofit(cjk: true)
      end
      private_class_method :write_summary_sheet

      def write_visual_diff_sheet(sheet, cell_diffs, formula_diffs, styles)
        notes = {}
        written = {}

        cell_diffs.each do |diff|
          key = [diff.row, diff.col]
          kind = classify_change(diff)
          val = case kind
                when :added
                  sanitize_cell_value(diff.right)
                when :removed
                  sanitize_cell_value(diff.left)
                else
                  "#{format_val(diff.left)} -> #{format_val(diff.right)}"
                end
          sheet.write_cell(diff.row, diff.col, val, style: styles[kind])
          written[key] = true
          (notes[key] ||= []) << build_cell_note(kind, diff)
        end

        formula_diffs.each do |diff|
          key = [diff.row, diff.col]
          unless written[key]
            sheet.write_cell(
              diff.row,
              diff.col,
              "#{format_val(diff.left)} -> #{format_val(diff.right)}",
              style: styles[:formula]
            )
            written[key] = true
          end
          (notes[key] ||= []) << "Formula Diff\nLeft: #{format_val(diff.left)}\nRight: #{format_val(diff.right)}"
        end

        notes.each do |(row_idx, col_idx), lines|
          text = lines.join("\n---\n")
          height = [70 + (lines.size - 1) * 40, 240].min
          sheet.add_note(row_idx, col_idx, text, author: "Oxcel", width: 240, height: height)
        end

        sheet.autofit(cjk: true)
      end
      private_class_method :write_visual_diff_sheet

      def collect_diff_sheets(result)
        names = []
        result.differences.each { |d| names << d.sheet unless names.include?(d.sheet) }
        result.formula_differences.each { |d| names << d.sheet unless names.include?(d.sheet) }
        names
      end
      private_class_method :collect_diff_sheets

      def allocate_sheet_tabs(sheet_names, summary_name)
        used = { summary_name.downcase => true }
        mapping = {}
        sheet_names.each do |orig|
          base = sanitize_sheet_name(orig, fallback: "Sheet")
          candidate = base
          counter = 2
          while used[candidate.downcase]
            suffix = "_#{counter}"
            candidate = "#{base.slice(0, MAX_SHEET_NAME_LENGTH - suffix.length)}#{suffix}"
            counter += 1
          end
          used[candidate.downcase] = true
          mapping[orig] = candidate
        end
        mapping
      end
      private_class_method :allocate_sheet_tabs

      def classify_change(diff)
        if diff.left.nil? && !diff.right.nil?
          :added
        elsif !diff.left.nil? && diff.right.nil?
          :removed
        else
          :modified
        end
      end
      private_class_method :classify_change

      def build_cell_note(kind, diff)
        left_label = diff.left.nil? ? "(empty)" : format_val(diff.left)
        right_label = diff.right.nil? ? "(empty)" : format_val(diff.right)
        "#{kind.to_s.capitalize}\nLeft: #{left_label}\nRight: #{right_label}"
      end
      private_class_method :build_cell_note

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

      def format_val(val)
        return "" if val.nil?
        return val.code if val.is_a?(ErrorValue)
        return val.to_s("F") if defined?(BigDecimal) && val.is_a?(BigDecimal)

        val.to_s
      end
      private_class_method :format_val

      def sanitize_sheet_name(name, fallback:)
        cleaned = name.to_s.gsub(INVALID_SHEET_CHARS, "_").strip
        cleaned = cleaned.sub(/\A'+/, "").sub(/'+\z/, "")
        cleaned = fallback if cleaned.empty?
        cleaned.slice(0, MAX_SHEET_NAME_LENGTH)
      end
      private_class_method :sanitize_sheet_name
    end
    private_constant :XlsxExporter
  end
end
