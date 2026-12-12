# frozen_string_literal: true

require_relative "../oxcel"
require_relative "diff/xlsx_exporter"

module Oxcel
  # Streaming O(1)-memory workbook diff engine for verifying migrations and regressions.
  module Diff
    # Represents a single cell-level difference between two workbooks.
    class CellDiff
      attr_reader :sheet, :row, :col, :left, :right

      def initialize(sheet:, row:, col:, left:, right:)
        @sheet = sheet
        @row = row
        @col = col
        @left = left
        @right = right
      end

      def cell_ref
        A1.format_cell(@row, @col)
      end

      def ==(other)
        other.is_a?(CellDiff) &&
          @sheet == other.sheet &&
          @row == other.row &&
          @col == other.col &&
          @left == other.left &&
          @right == other.right
      end

      def eql?(other)
        other.is_a?(CellDiff) &&
          @sheet.eql?(other.sheet) &&
          @row.eql?(other.row) &&
          @col.eql?(other.col) &&
          @left.eql?(other.left) &&
          @right.eql?(other.right)
      end

      def hash
        [CellDiff, @sheet, @row, @col, @left, @right].hash
      end

      def to_h
        {
          sheet: @sheet,
          row: @row,
          col: @col,
          cell_ref: cell_ref,
          left: @left,
          right: @right
        }
      end

      def to_s
        "#{@sheet}!#{cell_ref}: left=#{@left.inspect} right=#{@right.inspect}"
      end

      def inspect
        "#<#{self.class.name} #{@sheet}!#{cell_ref} left=#{@left.inspect} right=#{@right.inspect}>"
      end
    end

    # Result of comparing two workbooks via `Oxcel.diff`.
    class Result
      attr_reader :left_sheets, :right_sheets, :differences, :formula_differences,
                  :merged_differences, :truncated, :missing_sheets, :sheet_type_mismatches

      def initialize(
        left_sheets:,
        right_sheets:,
        differences:,
        formula_differences: [],
        merged_differences: {},
        truncated: false,
        cell_truncated: nil,
        formula_truncated: nil,
        sheets_matched: nil,
        compared_sheets: nil,
        missing_sheets: nil,
        sheet_type_mismatches: nil
      )
        @left_sheets = left_sheets
        @right_sheets = right_sheets
        @differences = differences
        @formula_differences = formula_differences
        @merged_differences = merged_differences
        @truncated = !!truncated
        @cell_truncated = cell_truncated.nil? ? @truncated : !!cell_truncated
        @formula_truncated = formula_truncated.nil? ? (@truncated && @differences.empty?) : !!formula_truncated
        @sheets_matched = sheets_matched.nil? ? (left_sheets == right_sheets) : !!sheets_matched
        @compared_sheets = compared_sheets || left_sheets
        @missing_sheets = missing_sheets || []
        @sheet_type_mismatches = sheet_type_mismatches || []
      end

      def sheets_match?
        @sheets_matched && sheet_types_match?
      end

      def sheet_types_match?
        @sheet_type_mismatches.empty?
      end

      def identical?
        sheets_match? && !@truncated && @differences.empty? && @formula_differences.empty? && @merged_differences.empty?
      end

      def different?
        !identical?
      end

      def truncated?
        @truncated
      end

      def summary
        return "Identical (#{@compared_sheets.size} sheet(s))" if identical?

        parts = []
        unless @sheets_matched
          if !@missing_sheets.empty?
            parts << "requested sheet(s) missing: #{@missing_sheets.inspect}"
          else
            parts << "sheet names differ (left=#{@left_sheets.inspect}, right=#{@right_sheets.inspect})"
          end
        end
        unless sheet_types_match?
          parts << "sheet types differ: #{@sheet_type_mismatches.inspect}"
        end
        unless @differences.empty?
          suffix = @cell_truncated ? "+ (truncated)" : ""
          parts << "#{@differences.size}#{suffix} cell difference(s)"
        end
        unless @formula_differences.empty?
          suffix = @formula_truncated ? "+ (truncated)" : ""
          parts << "#{@formula_differences.size}#{suffix} formula difference(s)"
        end
        unless @merged_differences.empty?
          parts << "merged regions differ in #{@merged_differences.keys.join(', ')}"
        end
        if @truncated && @differences.empty? && @formula_differences.empty? && @merged_differences.empty?
          parts << "differences found (truncated)"
        end
        parts.join("; ")
      end

      def to_s
        return summary if identical?

        lines = [summary]
        @differences.each { |diff| lines << "  #{diff}" }
        @formula_differences.each { |diff| lines << "  [formula] #{diff}" }
        @merged_differences.each do |sheet_name, pair|
          lines << "  [merged] #{sheet_name}: left=#{pair[:left].inspect} right=#{pair[:right].inspect}"
        end
        lines.join("\n")
      end

      def inspect
        "#<#{self.class.name} identical=#{identical?} differences=#{@differences.size}#{@truncated ? '+' : ''} " \
          "formulas=#{@formula_differences.size} merged=#{@merged_differences.size}>"
      end

      def to_xlsx(path = nil, summary_sheet: "Diff Summary", escape_formulas: true)
        if path.nil?
          XlsxExporter.build_bytes(self, summary_sheet: summary_sheet, escape_formulas: escape_formulas)
        else
          XlsxExporter.write(self, path, summary_sheet: summary_sheet, escape_formulas: escape_formulas)
        end
      end

      def to_xlsx_bytes(summary_sheet: "Diff Summary", escape_formulas: true)
        XlsxExporter.build_bytes(self, summary_sheet: summary_sheet, escape_formulas: escape_formulas)
      end
    end

    EOF_SENTINEL = Object.new.freeze
    private_constant :EOF_SENTINEL

    module_function

    def compare(
      left,
      right,
      sheets: nil,
      format_left: nil,
      format_right: nil,
      max_uncompressed_size: nil,
      tolerance: 0.0,
      ignore_trailing_nils: true,
      coerce_integers: true,
      max_diffs: 100,
      check_formulas: false,
      check_merged: false
    )
      tolerance_f = validate_options!(tolerance, max_diffs)

      with_readers(
        left,
        right,
        format_left: format_left,
        format_right: format_right,
        max_uncompressed_size: max_uncompressed_size
      ) do |left_reader, right_reader|
        left_names, right_names, common_sheets, sheets_matched, missing_sheets =
          resolve_sheets(left_reader, right_reader, sheets)

        if left_reader.equal?(right_reader)
          return Result.new(
            left_sheets: left_names,
            right_sheets: right_names,
            differences: [],
            formula_differences: [],
            merged_differences: {},
            truncated: false,
            sheets_matched: sheets_matched,
            compared_sheets: common_sheets,
            missing_sheets: missing_sheets
          )
        end

        sheet_type_mismatches, worksheet_set = inspect_sheet_types(left_reader, right_reader, common_sheets)

        differences = []
        formula_differences = []
        merged_differences = {}
        cell_truncated = false
        formula_truncated = false

        common_sheets.each do |sheet_name|
          next unless worksheet_set[sheet_name]

          unless cell_truncated
            cell_truncated = diff_sheet_cells(
              left_reader,
              right_reader,
              sheet_name,
              differences: differences,
              limit: max_diffs,
              tolerance: tolerance,
              tolerance_f: tolerance_f,
              ignore_trailing_nils: ignore_trailing_nils,
              coerce_integers: coerce_integers
            )
          end

          if check_formulas && !formula_truncated
            formula_truncated = diff_sheet_formulas(
              left_reader,
              right_reader,
              sheet_name,
              formula_differences: formula_differences,
              limit: max_diffs
            )
          end

          if check_merged
            diff_sheet_merged(left_reader, right_reader, sheet_name, merged_differences: merged_differences)
          end
        end

        Result.new(
          left_sheets: left_names,
          right_sheets: right_names,
          differences: differences,
          formula_differences: formula_differences,
          merged_differences: merged_differences,
          truncated: cell_truncated || formula_truncated,
          cell_truncated: cell_truncated,
          formula_truncated: formula_truncated,
          sheets_matched: sheets_matched,
          compared_sheets: common_sheets,
          missing_sheets: missing_sheets,
          sheet_type_mismatches: sheet_type_mismatches
        )
      end
    end

    def validate_options!(tolerance, max_diffs)
      unless tolerance.is_a?(Numeric) && !tolerance.is_a?(Complex)
        raise ArgumentError, "tolerance must be a finite real number >= 0, got #{tolerance.inspect}"
      end

      tolerance_f = tolerance.to_f
      if !tolerance_f.finite? || tolerance_f < 0.0
        raise ArgumentError, "tolerance must be a finite number >= 0, got #{tolerance.inspect}"
      end

      unless max_diffs.nil? || (max_diffs.is_a?(Integer) && max_diffs >= 0)
        raise ArgumentError, "max_diffs must be an Integer >= 0 or nil, got #{max_diffs.inspect}"
      end

      tolerance_f
    end
    private_class_method :validate_options!

    def with_readers(left, right, format_left:, format_right:, max_uncompressed_size: nil)
      left_owned = !left.is_a?(Reader)
      right_owned = !right.is_a?(Reader)
      left_reader = nil
      right_reader = nil

      begin
        left_reader = left_owned ? Reader.new(left, format: format_left, max_uncompressed_size: max_uncompressed_size) : left
        if left_owned && right_owned && left.equal?(right) && format_left&.to_s == format_right&.to_s
          right_reader = left_reader
          right_owned = false
        else
          right_reader = right_owned ? Reader.new(right, format: format_right, max_uncompressed_size: max_uncompressed_size) : right
        end

        raise ClosedWorkbookError, "reader already closed" if left_reader.closed? || right_reader.closed?

        yield left_reader, right_reader
      ensure
        left_reader.close if left_owned && left_reader
        right_reader.close if right_owned && right_reader
      end
    end
    private_class_method :with_readers

    def resolve_sheets(left_reader, right_reader, sheets)
      left_names = left_reader.sheet_names
      right_names = right_reader.sheet_names

      if sheets
        target_sheets = Array(sheets).map(&:to_s)
        missing_sheets = (target_sheets - left_names) | (target_sheets - right_names)
        sheets_matched = missing_sheets.empty?
        common_sheets = target_sheets & left_names & right_names
      else
        missing_sheets = nil
        sheets_matched = (left_names == right_names)
        common_sheets = left_names & right_names
      end

      [left_names, right_names, common_sheets, sheets_matched, missing_sheets]
    end
    private_class_method :resolve_sheets

    def inspect_sheet_types(left_reader, right_reader, common_sheets)
      left_meta = left_reader.sheets_metadata
      right_meta = right_reader.sheets_metadata
      left_types = left_meta.each_with_object({}) { |meta, acc| acc[meta[:name]] = meta[:type] }
      right_types = right_meta.each_with_object({}) { |meta, acc| acc[meta[:name]] = meta[:type] }
      mismatches = common_sheets.reject { |sheet_name| left_types[sheet_name] == right_types[sheet_name] }

      left_worksheets = left_meta.select { |meta| meta[:type] == :worksheet }.map { |meta| meta[:name] }
      right_worksheets = right_meta.select { |meta| meta[:type] == :worksheet }.map { |meta| meta[:name] }
      worksheet_set = (left_worksheets & right_worksheets).each_with_object({}) { |sheet_name, acc| acc[sheet_name] = true }

      [mismatches, worksheet_set]
    end
    private_class_method :inspect_sheet_types

    def diff_sheet_cells(
      left_reader,
      right_reader,
      sheet_name,
      differences:,
      limit:,
      tolerance:,
      tolerance_f:,
      ignore_trailing_nils:,
      coerce_integers:
    )
      left_fib = row_stream_fiber(left_reader, sheet_name, coerce_integers: coerce_integers)
      right_fib = row_stream_fiber(right_reader, sheet_name, coerce_integers: coerce_integers)
      truncated = false
      row_idx = 0

      begin
        loop do
          left_row, left_done = next_from_fiber(left_fib)
          right_row, right_done = next_from_fiber(right_fib)
          break if left_done && right_done

          left_cells = normalize_row(left_row || [], ignore_trailing_nils: ignore_trailing_nils)
          right_cells = normalize_row(right_row || [], ignore_trailing_nils: ignore_trailing_nils)
          max_cols = left_cells.size >= right_cells.size ? left_cells.size : right_cells.size

          if !ignore_trailing_nils && left_done != right_done && max_cols == 0
            if limit && differences.size >= limit
              truncated = true
              break
            end
            differences << CellDiff.new(
              sheet: sheet_name,
              row: row_idx,
              col: 0,
              left: left_done ? nil : left_cells[0],
              right: right_done ? nil : right_cells[0]
            )
          end

          col_idx = 0
          while col_idx < max_cols
            left_present = !left_done && col_idx < left_cells.size
            right_present = !right_done && col_idx < right_cells.size
            left_val = left_present ? left_cells[col_idx] : nil
            right_val = right_present ? right_cells[col_idx] : nil
            present_mismatch = !ignore_trailing_nils && left_present != right_present

            if present_mismatch || !values_equal?(left_val, right_val, tolerance: tolerance, tolerance_f: tolerance_f)
              if limit && differences.size >= limit
                truncated = true
                break
              end
              differences << CellDiff.new(
                sheet: sheet_name,
                row: row_idx,
                col: col_idx,
                left: left_val,
                right: right_val
              )
            end
            col_idx += 1
          end

          break if truncated
          row_idx += 1
        end
      ensure
        left_fib.kill if left_fib&.alive?
        right_fib.kill if right_fib&.alive?
      end

      truncated
    end
    private_class_method :diff_sheet_cells

    def diff_sheet_formulas(left_reader, right_reader, sheet_name, formula_differences:, limit:)
      left_formulas = left_reader.formulas(sheet_name)
      right_formulas = right_reader.formulas(sheet_name)

      (left_formulas.keys | right_formulas.keys).sort.each do |coord|
        next if left_formulas[coord] == right_formulas[coord]

        return true if limit && formula_differences.size >= limit

        formula_differences << CellDiff.new(
          sheet: sheet_name,
          row: coord[0],
          col: coord[1],
          left: left_formulas[coord],
          right: right_formulas[coord]
        )
      end

      false
    end
    private_class_method :diff_sheet_formulas

    def diff_sheet_merged(left_reader, right_reader, sheet_name, merged_differences:)
      left_merged = left_reader.merged_regions(sheet_name).sort
      right_merged = right_reader.merged_regions(sheet_name).sort
      return if left_merged == right_merged

      merged_differences[sheet_name] = { left: left_merged, right: right_merged }
    end
    private_class_method :diff_sheet_merged

    def row_stream_fiber(reader, sheet_name, coerce_integers:)
      Fiber.new do
        reader.each_row(sheet_name, coerce_integers: coerce_integers, preserve_leading_empty: true) do |row|
          Fiber.yield(row)
        end
        EOF_SENTINEL
      end
    end
    private_class_method :row_stream_fiber

    def next_from_fiber(fib)
      return [nil, true] unless fib.alive?

      val = fib.resume
      val.equal?(EOF_SENTINEL) ? [nil, true] : [val, false]
    end
    private_class_method :next_from_fiber

    def normalize_row(row, ignore_trailing_nils:)
      return row unless ignore_trailing_nils

      last = row.size - 1
      last -= 1 while last >= 0 && row[last].nil?
      last < 0 ? [] : row[0..last]
    end
    private_class_method :normalize_row

    def values_equal?(left, right, tolerance:, tolerance_f: tolerance.to_f)
      return true if left == right
      return true if left.is_a?(Float) && right.is_a?(Float) && left.nan? && right.nan?
      return false if left.nil? || right.nil?
      return false if tolerance_f == 0.0

      if left.is_a?(Numeric) && right.is_a?(Numeric) && !left.is_a?(Complex) && !right.is_a?(Complex)
        if !left.is_a?(Float) && !right.is_a?(Float)
          return false if (left.respond_to?(:finite?) && !left.finite?) || (right.respond_to?(:finite?) && !right.finite?)

          return (left - right).abs <= tolerance
        end

        left_f = left.to_f
        right_f = right.to_f
        return left_f.finite? && right_f.finite? && (left_f - right_f).abs <= tolerance_f
      end

      false
    end
    private_class_method :values_equal?
  end
end
