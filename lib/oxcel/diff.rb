# frozen_string_literal: true

module Oxcel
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

    # Excel A1-style reference (e.g. [0, 0] => "A1", [3, 27] => "AB4")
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
    alias eql? ==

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
  class DiffResult
    attr_reader :left_sheets, :right_sheets, :differences, :formula_differences, :merged_differences, :truncated

    def initialize(
      left_sheets:,
      right_sheets:,
      differences:,
      formula_differences: [],
      merged_differences: {},
      truncated: false,
      sheet_names_matched: nil,
      compared_sheets: nil
    )
      @left_sheets = left_sheets
      @right_sheets = right_sheets
      @differences = differences
      @formula_differences = formula_differences
      @merged_differences = merged_differences
      @truncated = truncated
      @sheet_names_matched = sheet_names_matched.nil? ? (left_sheets == right_sheets) : sheet_names_matched
      @compared_sheets = compared_sheets || left_sheets
    end

    def sheet_names_match?
      @sheet_names_matched
    end

    def identical?
      @sheet_names_matched && @differences.empty? && @formula_differences.empty? && @merged_differences.empty?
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
      unless @sheet_names_matched
        parts << "sheet names differ (left=#{@left_sheets.inspect}, right=#{@right_sheets.inspect})"
      end
      unless @differences.empty?
        suffix = @truncated ? "+ (truncated)" : ""
        parts << "#{@differences.size}#{suffix} cell difference(s)"
      end
      unless @formula_differences.empty?
        parts << "#{@formula_differences.size} formula difference(s)"
      end
      unless @merged_differences.empty?
        parts << "merged regions differ in #{@merged_differences.keys.join(', ')}"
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
  end

  # Streaming O(1)-memory workbook diff engine for verifying migrations and regressions.
  module Diff
    module_function

    def compare(
      left,
      right,
      sheets: nil,
      format_left: nil,
      format_right: nil,
      tolerance: 0.0,
      ignore_trailing_nils: true,
      coerce_integers: true,
      max_diffs: 100,
      check_formulas: false,
      check_merged: false
    )
      tol = tolerance.to_f
      if !tol.finite? || tol < 0.0
        raise ArgumentError, "tolerance must be a finite number >= 0, got #{tolerance.inspect}"
      end

      left_owned = !left.is_a?(Reader)
      right_owned = !right.is_a?(Reader)
      left_reader = left_owned ? Reader.new(left, format: format_left) : left
      right_reader = right_owned ? Reader.new(right, format: format_right) : right

      begin
        left_names = left_reader.sheet_names
        right_names = right_reader.sheet_names

        if sheets
          target_sheets = Array(sheets).map(&:to_s)
          missing_left = target_sheets - left_names
          missing_right = target_sheets - right_names
          sheet_names_matched = missing_left.empty? && missing_right.empty?
          common_sheets = target_sheets & left_names & right_names
        else
          sheet_names_matched = (left_names == right_names)
          common_sheets = left_names & right_names
        end

        if left_reader.equal?(right_reader)
          return DiffResult.new(
            left_sheets: left_names,
            right_sheets: right_names,
            differences: [],
            formula_differences: [],
            merged_differences: {},
            truncated: false,
            sheet_names_matched: sheet_names_matched,
            compared_sheets: common_sheets
          )
        end

        differences = []
        formula_differences = []
        merged_differences = {}
        truncated = false
        limit = max_diffs && max_diffs > 0 ? max_diffs : nil

        common_sheets.each do |sheet_name|
          break if truncated

          left_fib = row_stream_fiber(left_reader, sheet_name, coerce_integers: coerce_integers)
          right_fib = row_stream_fiber(right_reader, sheet_name, coerce_integers: coerce_integers)

          begin
            row_idx = 0
            loop do
              left_row, left_done = next_from_fiber(left_fib)
              right_row, right_done = next_from_fiber(right_fib)
              break if left_done && right_done

              l_cells = normalize_row(left_row || [], ignore_trailing_nils: ignore_trailing_nils)
              r_cells = normalize_row(right_row || [], ignore_trailing_nils: ignore_trailing_nils)
              max_cols = l_cells.size >= r_cells.size ? l_cells.size : r_cells.size

              col_idx = 0
              while col_idx < max_cols
                l_val = l_cells[col_idx]
                r_val = r_cells[col_idx]
                unless values_equal?(l_val, r_val, tolerance: tolerance)
                  if limit && differences.size >= limit
                    truncated = true
                    break
                  end
                  differences << CellDiff.new(
                    sheet: sheet_name,
                    row: row_idx,
                    col: col_idx,
                    left: l_val,
                    right: r_val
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

          if check_formulas
            left_formulas = left_reader.formulas(sheet_name)
            right_formulas = right_reader.formulas(sheet_name)
            (left_formulas.keys | right_formulas.keys).sort.each do |coord|
              next if left_formulas[coord] == right_formulas[coord]

              formula_differences << CellDiff.new(
                sheet: sheet_name,
                row: coord[0],
                col: coord[1],
                left: left_formulas[coord],
                right: right_formulas[coord]
              )
            end
          end

          if check_merged
            left_merged = left_reader.merged_regions(sheet_name).sort
            right_merged = right_reader.merged_regions(sheet_name).sort
            if left_merged != right_merged
              merged_differences[sheet_name] = { left: left_merged, right: right_merged }
            end
          end
        end

        DiffResult.new(
          left_sheets: left_names,
          right_sheets: right_names,
          differences: differences,
          formula_differences: formula_differences,
          merged_differences: merged_differences,
          truncated: truncated,
          sheet_names_matched: sheet_names_matched,
          compared_sheets: common_sheets
        )
      ensure
        left_reader.close if left_owned && left_reader
        right_reader.close if right_owned && right_reader
      end
    end

    def col_index_to_letters(index)
      A1.col_to_letters(index)
    end

    EOF_SENTINEL = Object.new.freeze
    private_constant :EOF_SENTINEL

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

    def values_equal?(left, right, tolerance:)
      return true if left == right
      return true if left.is_a?(Float) && right.is_a?(Float) && left.nan? && right.nan?
      return false if left.nil? || right.nil?

      if left.is_a?(Numeric) && right.is_a?(Numeric)
        return (left.to_f - right.to_f).abs <= tolerance.to_f
      end

      false
    end
    private_class_method :values_equal?
  end
end
