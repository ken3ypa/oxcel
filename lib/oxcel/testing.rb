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

        if source.is_a?(String)
          raw = source.b
          if raw.start_with?("PK\x03\x04".b) || raw.start_with?("\xD0\xCF\x11\xE0".b)
            return Oxcel::Reader.from_bytes(raw)
          end
        end

        if source.respond_to?(:read) && source.respond_to?(:rewind)
          begin
            source.rewind if !source.respond_to?(:pos) || source.pos > 0
          rescue Errno::ESPIPE, IOError
            nil
          end
        end
        Oxcel::Reader.new(source)
      end

      def with_reader(source)
        owned = !source.is_a?(Oxcel::Reader)
        reader = open_source(source)
        yield reader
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
    end

    class SheetMatcher
      def initialize(sheet_name)
        @sheet_name = sheet_name.to_s
        @expected_rows = nil
        @coerce_integers = true
        @expand_merged = false
        @failure_message = nil
      end

      def with_rows(expected_rows, coerce_integers: true, expand_merged: false)
        @expected_rows = expected_rows
        @coerce_integers = coerce_integers
        @expand_merged = expand_merged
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
