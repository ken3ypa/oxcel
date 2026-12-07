# frozen_string_literal: true

module Oxcel
  module Schema
    class Importer
      attr_reader :header_row_number

      def initialize(config)
        @config = config
        @columns = config.columns
        @header_row_number = nil
      end

      def import(path_or_io, sheet: nil, format: nil, password: nil, max_errors: 100)
        unless max_errors.nil? || (max_errors.is_a?(Integer) && max_errors >= 0)
          raise ArgumentError, "max_errors must be an Integer >= 0 or nil, got #{max_errors.inspect}"
        end

        rows = []
        errors = []
        total_rows = 0
        truncated = false
        limit = max_errors

        stream(path_or_io, sheet: sheet, format: format, password: password) do |record, row_errors, _line, is_header_error|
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

        Result.new(
          rows: rows,
          errors: errors,
          total_rows: total_rows,
          header_row_number: @header_row_number,
          truncated: truncated
        )
      end

      def each_valid_row(path_or_io, sheet: nil, format: nil, password: nil, on_error: nil)
        stream(path_or_io, sheet: sheet, format: format, password: password) do |record, row_errors, line_number, _is_header_error|
          if row_errors.empty?
            yield record, line_number
          elsif on_error.respond_to?(:call)
            on_error.call(row_errors, line_number)
          end
        end
        nil
      end

      private

      def stream(path_or_io, sheet:, format:, password: nil)
        Oxcel.open(path_or_io, format: format, password: password) do |reader|
          target_sheet = resolve_target_sheet(reader, sheet)
          header_line, col_map = HeaderMatcher.locate(reader, target_sheet, @config, @columns)
          @header_row_number = header_line

          missing_required = @columns.select { |col| col.required && !col_map.key?(col.name) }
          unless missing_required.empty?
            err_line = header_line || (@config.header_row.is_a?(Integer) ? @config.header_row : 1)
            missing_errors = missing_required.map do |col|
              Issue.new(
                row: err_line - 1,
                col: -1,
                column: col.name,
                value: nil,
                message: "required header #{col.header.inspect} not found"
              )
            end
            yield({}, missing_errors, err_line, true)
            return
          end

          if !@columns.empty? && col_map.empty?
            err_line = header_line || (@config.header_row.is_a?(Integer) ? @config.header_row : 1)
            yield(
              {},
              [
                Issue.new(
                  row: err_line - 1,
                  col: -1,
                  column: @columns.first.name,
                  value: nil,
                  message: "no matching headers found for schema columns"
                )
              ],
              err_line,
              true
            )
            return
          end

          return if header_line.nil?

          unstripped_indices = build_unstripped_indices(col_map)
          line_num = 0
          reader.each_row(
            target_sheet,
            coerce_integers: true,
            skip_empty: false,
            expand_merged: @config.expand_merged,
            preserve_leading_empty: true
          ) do |raw_row|
            line_num += 1
            next if line_num <= header_line
            next if blank_data_row?(raw_row, unstripped_indices)

            record, row_errors = parse_and_validate_row(raw_row, line_num - 1, col_map)
            yield record, row_errors, line_num, false
          end
        end
      end

      def resolve_target_sheet(reader, sheet)
        return sheet unless sheet.nil? && @config.sheet_name

        reader.sheet_names.find { |name| name == @config.sheet_name } ||
          reader.sheet_names.find { |name| name.casecmp?(@config.sheet_name) }
      end

      def build_unstripped_indices(col_map)
        @columns.each_with_object({}) do |col, acc|
          next if col.strip

          idx = col_map[col.name]
          acc[idx] = true unless idx.nil?
        end
      end

      def blank_data_row?(raw_row, unstripped_indices)
        raw_row.each_with_index.all? do |cell, idx|
          if cell.nil?
            true
          elsif cell.is_a?(String)
            unstripped_indices[idx] ? cell.empty? : Coercer.strip_whitespace(cell).empty?
          else
            false
          end
        end
      end

      def parse_and_validate_row(raw_row, row_idx, col_map)
        record = {}
        row_errors = []

        @columns.each do |col|
          col_idx = col_map[col.name]
          raw_val = col_idx.nil? ? nil : raw_row[col_idx]

          if raw_val.is_a?(ErrorValue)
            row_errors << Issue.new(
              row: row_idx,
              col: col_idx || -1,
              column: col.name,
              value: raw_val,
              message: "cell contains Excel formula error #{raw_val.code}"
            )
            next
          end

          coerced, err_msg = Coercer.coerce_value(raw_val, col)
          if err_msg
            row_errors << Issue.new(
              row: row_idx,
              col: col_idx || -1,
              column: col.name,
              value: raw_val,
              message: err_msg
            )
            next
          end

          if coerced.nil?
            if col.required
              row_errors << Issue.new(
                row: row_idx,
                col: col_idx || -1,
                column: col.name,
                value: raw_val,
                message: "is required"
              )
              next
            end
            default_val = col.default.respond_to?(:call) ? col.default.call : col.default
            unless default_val.nil?
              coerced, default_err = Coercer.coerce_value(default_val, col)
              if default_err
                row_errors << Issue.new(
                  row: row_idx,
                  col: col_idx || -1,
                  column: col.name,
                  value: default_val,
                  message: default_err
                )
                next
              end
            end
            if coerced.is_a?(String) || coerced.is_a?(Array) || coerced.is_a?(Hash)
              coerced = coerced.dup
            end
          end

          record[col.name] = coerced
        end

        @columns.each do |col|
          next unless record.key?(col.name)

          val = record[col.name]
          next if val.nil?

          col_idx = col_map[col.name] || -1
          Coercer.validate_constraints(val, col, record).each do |msg|
            row_errors << Issue.new(
              row: row_idx,
              col: col_idx,
              column: col.name,
              value: val,
              message: msg
            )
          end
        end

        [record, row_errors]
      end
    end
    private_constant :Importer
  end
end
