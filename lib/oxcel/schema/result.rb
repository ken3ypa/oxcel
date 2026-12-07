# frozen_string_literal: true

module Oxcel
  module Schema
    # Represents a single cell-level validation or coercion issue from `Oxcel::Schema.import`.
    # Both `row` and `col` are 0-indexed; `row_number` returns the 1-indexed Excel row number.
    class Issue
      attr_reader :row, :col, :column, :value, :message

      def initialize(row:, col:, column:, value:, message:)
        @row = row
        @col = col
        @column = column
        @value = value
        @message = message.to_s
      end

      def row_number
        @row + 1
      end

      def cell_ref
        return "Row #{row_number}" if @col.nil? || @col < 0

        A1.format_cell(@row, @col)
      end

      def to_h
        {
          cell_ref: cell_ref,
          row: @row,
          row_number: row_number,
          col: @col,
          column: @column,
          value: @value,
          message: @message
        }
      end

      def ==(other)
        other.is_a?(Issue) &&
          @row == other.row &&
          @col == other.col &&
          @column == other.column &&
          @value == other.value &&
          @message == other.message
      end

      def eql?(other)
        other.is_a?(Issue) &&
          @row.eql?(other.row) &&
          @col.eql?(other.col) &&
          @column.eql?(other.column) &&
          @value.eql?(other.value) &&
          @message.eql?(other.message)
      end

      def hash
        [Issue, @row, @col, @column, @value, @message].hash
      end

      def to_s
        "#{cell_ref} (#{@column}): #{@message}"
      end

      def inspect
        "#<#{self.class.name} cell_ref=#{cell_ref.inspect} column=#{@column.inspect} message=#{@message.inspect}>"
      end
    end

    # Aggregate result returned by `Oxcel::Schema.import`.
    class Result
      attr_reader :rows, :errors, :total_rows, :header_row_number, :truncated

      def initialize(rows:, errors:, total_rows:, header_row_number: nil, truncated: false)
        @rows = rows
        @errors = errors
        @total_rows = total_rows
        @header_row_number = header_row_number
        @truncated = !!truncated
      end

      def valid?
        @errors.empty? && !@truncated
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
  end
end
