# frozen_string_literal: true

require "stringio"
require_relative "../oxcel"

module Oxcel
  # Testing helpers for Minitest and RSpec suites.
  #
  # Minitest:
  #   require "oxcel/testing"
  #   class OrdersExportTest < Minitest::Test
  #     include Oxcel::Testing::MinitestAssertions
  #     ...
  #   end
  #
  # RSpec:
  #   require "oxcel/testing"
  #   RSpec.configure { |config| config.include Oxcel::Testing::RSpecMatchers }
  module Testing
    module Helpers
      module_function

      def open_source(source)
        return source if source.is_a?(Oxcel::Reader)
        return Oxcel::Reader.from_bytes(source.b) if Input.spreadsheet_bytes?(source)

        Input.rewind_io(source) if source.respond_to?(:read)
        Oxcel::Reader.new(source)
      end

      def with_reader(source, &block)
        owned = !source.is_a?(Oxcel::Reader)
        reader = open_source(source)
        block.call(reader)
      ensure
        reader.close if owned && reader
      end
    end

    module MinitestAssertions
      def assert_xlsx_equal(expected, actual, tolerance: 0.0, check_formulas: false, check_merged: false, message: nil)
        Helpers.with_reader(expected) do |left_reader|
          Helpers.with_reader(actual) do |right_reader|
            result = Oxcel.diff(
              left_reader,
              right_reader,
              tolerance: tolerance,
              check_formulas: check_formulas,
              check_merged: check_merged
            )
            assert result.identical?, (message ? "#{message}\n#{result}" : result.to_s)
          end
        end
      end

      def assert_xlsx_sheet(source, sheet_name, message = nil)
        Helpers.with_reader(source) do |reader|
          assert_includes reader.sheet_names, sheet_name.to_s,
                          message || "Expected workbook to include sheet #{sheet_name.inspect}, got #{reader.sheet_names.inspect}"
        end
      end

      def assert_xlsx_rows(source, expected_rows, sheet: nil, coerce_integers: true, expand_merged: false, message: nil)
        Helpers.with_reader(source) do |reader|
          actual_rows = reader.read(sheet, coerce_integers: coerce_integers, expand_merged: expand_merged)
          assert_equal expected_rows, actual_rows, message
        end
      end

      def assert_xlsx_column_format(source, col, expected_format, sheet: nil, message: nil)
        Helpers.with_reader(source) do |reader|
          formats = reader.column_formats(sheet)
          assert_equal expected_format, formats[col],
                       message || "Expected column #{col} format to be #{expected_format.inspect}, got #{formats[col].inspect}"
        end
      end

      def assert_xlsx_cell_format(source, row, col, expected_format, sheet: nil, message: nil)
        Helpers.with_reader(source) do |reader|
          formats = reader.cell_formats(sheet)
          assert_equal expected_format, formats[[row, col]],
                       message || "Expected cell [#{row}, #{col}] format to be #{expected_format.inspect}, got #{formats[[row, col]].inspect}"
        end
      end
    end

    class SheetMatcher
      def initialize(sheet_name)
        @sheet_name = sheet_name.to_s
        @expected_rows = nil
        @coerce_integers = true
        @expand_merged = false
        @expected_column_formats = {}
        @expected_cell_formats = {}
        @failure_message = nil
      end

      def with_rows(expected_rows, coerce_integers: true, expand_merged: false)
        @expected_rows = expected_rows
        @coerce_integers = coerce_integers
        @expand_merged = expand_merged
        self
      end

      def with_column_format(col, expected_format)
        @expected_column_formats[col] = expected_format
        self
      end

      def with_cell_format(row, col, expected_format)
        @expected_cell_formats[[row, col]] = expected_format
        self
      end

      def matches?(actual)
        @failure_message = nil
        Helpers.with_reader(actual) do |reader|
          unless reader.sheet_names.include?(@sheet_name)
            @failure_message = "expected workbook to have sheet #{@sheet_name.inspect}, got #{reader.sheet_names.inspect}"
            return false
          end

          if @expected_rows
            actual_rows = reader.read(@sheet_name, coerce_integers: @coerce_integers, expand_merged: @expand_merged)
            if actual_rows != @expected_rows
              @failure_message = "expected sheet #{@sheet_name.inspect} rows to equal #{@expected_rows.inspect}, got #{actual_rows.inspect}"
              return false
            end
          end

          unless @expected_column_formats.empty?
            actual_col_formats = reader.column_formats(@sheet_name)
            @expected_column_formats.each do |col, expected_fmt|
              if actual_col_formats[col] != expected_fmt
                @failure_message = "expected sheet #{@sheet_name.inspect} column #{col} format to be #{expected_fmt.inspect}, got #{actual_col_formats[col].inspect}"
                return false
              end
            end
          end

          unless @expected_cell_formats.empty?
            actual_cell_formats = reader.cell_formats(@sheet_name)
            @expected_cell_formats.each do |coords, expected_fmt|
              if actual_cell_formats[coords] != expected_fmt
                @failure_message = "expected sheet #{@sheet_name.inspect} cell #{coords.inspect} format to be #{expected_fmt.inspect}, got #{actual_cell_formats[coords].inspect}"
                return false
              end
            end
          end

          true
        end
      end

      def failure_message
        @failure_message || "expected workbook to match sheet #{@sheet_name.inspect}"
      end

      def failure_message_when_negated
        if @expected_rows
          "expected workbook not to have sheet #{@sheet_name.inspect} with rows #{@expected_rows.inspect}"
        else
          "expected workbook not to have sheet #{@sheet_name.inspect}"
        end
      end
    end

    module RSpecMatchers
      def have_sheet(sheet_name)
        SheetMatcher.new(sheet_name)
      end
    end
  end
end
