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

      def import(
        path_or_io,
        sheet: nil,
        format: nil,
        password: nil,
        max_uncompressed_size: nil,
        max_errors: 100,
        strict_sheet: nil,
        duplicate_headers: nil,
        strict: nil,
        locale: nil
      )
        run_import(
          path_or_io,
          bytes_mode: false,
          sheet: sheet,
          format: format,
          password: password,
          max_uncompressed_size: max_uncompressed_size,
          max_errors: max_errors,
          strict_sheet: strict_sheet,
          duplicate_headers: duplicate_headers,
          strict: strict,
          locale: locale
        )
      end

      def import_bytes(
        bytes,
        sheet: nil,
        format: nil,
        password: nil,
        max_uncompressed_size: nil,
        max_errors: 100,
        strict_sheet: nil,
        duplicate_headers: nil,
        strict: nil,
        locale: nil
      )
        run_import(
          bytes,
          bytes_mode: true,
          sheet: sheet,
          format: format,
          password: password,
          max_uncompressed_size: max_uncompressed_size,
          max_errors: max_errors,
          strict_sheet: strict_sheet,
          duplicate_headers: duplicate_headers,
          strict: strict,
          locale: locale
        )
      end

      def each_valid_row(
        path_or_io,
        sheet: nil,
        format: nil,
        password: nil,
        max_uncompressed_size: nil,
        on_error: nil,
        strict_sheet: nil,
        duplicate_headers: nil,
        strict: nil,
        locale: nil,
        &block
      )
        run_each_valid_row(
          path_or_io,
          bytes_mode: false,
          sheet: sheet,
          format: format,
          password: password,
          max_uncompressed_size: max_uncompressed_size,
          on_error: on_error,
          strict_sheet: strict_sheet,
          duplicate_headers: duplicate_headers,
          strict: strict,
          locale: locale,
          &block
        )
      end

      def each_valid_row_bytes(
        bytes,
        sheet: nil,
        format: nil,
        password: nil,
        max_uncompressed_size: nil,
        on_error: nil,
        strict_sheet: nil,
        duplicate_headers: nil,
        strict: nil,
        locale: nil,
        &block
      )
        run_each_valid_row(
          bytes,
          bytes_mode: true,
          sheet: sheet,
          format: format,
          password: password,
          max_uncompressed_size: max_uncompressed_size,
          on_error: on_error,
          strict_sheet: strict_sheet,
          duplicate_headers: duplicate_headers,
          strict: strict,
          locale: locale,
          &block
        )
      end

      private

      def run_import(
        source,
        bytes_mode:,
        sheet:,
        format:,
        password:,
        max_uncompressed_size:,
        max_errors:,
        strict_sheet:,
        duplicate_headers:,
        strict:,
        locale:
      )
        unless max_errors.nil? || (max_errors.is_a?(Integer) && max_errors >= 0)
          raise ArgumentError, "max_errors must be an Integer >= 0 or nil, got #{max_errors.inspect}"
        end

        effective_locale = resolve_locale(locale)
        rows = []
        errors = []
        source_rows = []
        total_rows = 0
        truncated = false
        limit = max_errors

        stream(
          source,
          bytes_mode: bytes_mode,
          sheet: sheet,
          format: format,
          password: password,
          max_uncompressed_size: max_uncompressed_size,
          strict_sheet: strict_sheet,
          duplicate_headers: duplicate_headers,
          strict: strict,
          locale: effective_locale,
          source_rows: source_rows
        ) do |record, row_errors, _line, is_header_error|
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
        end

        Result.new(
          rows: rows,
          errors: errors,
          total_rows: total_rows,
          header_row_number: @header_row_number,
          truncated: truncated,
          sheet_name: @resolved_sheet_name,
          source_rows: source_rows,
          locale: effective_locale
        )
      end

      def run_each_valid_row(
        source,
        bytes_mode:,
        sheet:,
        format:,
        password:,
        max_uncompressed_size:,
        on_error:,
        strict_sheet:,
        duplicate_headers:,
        strict:,
        locale:
      )
        effective_locale = resolve_locale(locale)
        stream(
          source,
          bytes_mode: bytes_mode,
          sheet: sheet,
          format: format,
          password: password,
          max_uncompressed_size: max_uncompressed_size,
          strict_sheet: strict_sheet,
          duplicate_headers: duplicate_headers,
          strict: strict,
          locale: effective_locale
        ) do |record, row_errors, line_number, _is_header_error|
          if row_errors.empty?
            yield record, line_number
          elsif on_error.respond_to?(:call)
            on_error.call(row_errors, line_number)
          end
        end
        nil
      end

      def resolve_locale(locale)
        if !locale.nil?
          Messages.normalize_locale(locale)
        elsif !@config.locale.nil?
          Messages.normalize_locale(@config.locale)
        else
          Oxcel.config.locale
        end
      end

      def open_reader(source, bytes_mode:, format:, password:, max_uncompressed_size:, &block)
        if bytes_mode
          Oxcel.open_bytes(source, format: format, password: password, max_uncompressed_size: max_uncompressed_size, &block)
        else
          Oxcel.open(source, format: format, password: password, max_uncompressed_size: max_uncompressed_size, &block)
        end
      end

      def resolve_strict_options(strict_sheet, duplicate_headers, strict)
        effective_strict = strict.nil? ? !!@config.strict : !!strict
        effective_strict_sheet = if !strict_sheet.nil?
                                   !!strict_sheet
                                 elsif !@config.strict_sheet.nil?
                                   !!@config.strict_sheet
                                 elsif effective_strict
                                   true
                                 else
                                   !!Oxcel.config.strict_sheet
                                 end
        effective_dup = if !duplicate_headers.nil?
                          Configuration.normalize_duplicate_headers(duplicate_headers)
                        elsif !@config.duplicate_headers.nil?
                          Configuration.normalize_duplicate_headers(@config.duplicate_headers)
                        elsif effective_strict
                          :raise
                        else
                          Oxcel.config.duplicate_headers
                        end
        [effective_strict_sheet, effective_dup]
      end

      def stream(
        source,
        bytes_mode:,
        sheet:,
        format:,
        password: nil,
        max_uncompressed_size: nil,
        strict_sheet: nil,
        duplicate_headers: nil,
        strict: nil,
        locale: :en,
        source_rows: nil
      )
        effective_strict_sheet, effective_dup = resolve_strict_options(strict_sheet, duplicate_headers, strict)
        open_reader(source, bytes_mode: bytes_mode, format: format, password: password, max_uncompressed_size: max_uncompressed_size) do |reader|
          target_sheet = resolve_target_sheet(reader, sheet, strict_sheet: effective_strict_sheet)
          @resolved_sheet_name = resolve_sheet_display_name(reader, target_sheet)
          header_line, col_map = HeaderMatcher.locate(
            reader,
            target_sheet,
            @config,
            @columns,
            duplicate_headers: effective_dup
          )
          @header_row_number = header_line

          missing_required = @columns.select { |col| col.required && !col_map.key?(col.name) }
          unless missing_required.empty?
            collect_source_rows(reader, target_sheet, source_rows)
            err_line = header_line || (@config.header_row.is_a?(Integer) ? @config.header_row : 1)
            missing_errors = missing_required.map do |col|
              params = { header: col.header.inspect }
              Issue.new(
                row: err_line - 1,
                col: -1,
                column: col.name,
                value: nil,
                code: :missing_header,
                params: params,
                message: Messages.format(:missing_header, locale: locale, **params)
              )
            end
            yield({}, missing_errors, err_line, true)
            return
          end

          if !@columns.empty? && col_map.empty?
            collect_source_rows(reader, target_sheet, source_rows)
            err_line = header_line || (@config.header_row.is_a?(Integer) ? @config.header_row : 1)
            yield(
              {},
              [
                Issue.new(
                  row: err_line - 1,
                  col: -1,
                  column: @columns.first.name,
                  value: nil,
                  code: :no_matching_headers,
                  params: {},
                  message: Messages.format(:no_matching_headers, locale: locale)
                )
              ],
              err_line,
              true
            )
            return
          end

          if header_line.nil?
            collect_source_rows(reader, target_sheet, source_rows)
            return
          end

          unstripped_indices = build_unstripped_indices(col_map)
          seen_unique = build_unique_trackers
          line_num = 0
          reader.each_row(
            target_sheet,
            coerce_integers: true,
            skip_empty: false,
            expand_merged: @config.expand_merged,
            preserve_leading_empty: true
          ) do |raw_row|
            line_num += 1
            source_rows << raw_row if source_rows
            next if line_num <= header_line
            next if blank_data_row?(raw_row, unstripped_indices)

            record, row_errors = parse_and_validate_row(
              raw_row,
              line_num - 1,
              col_map,
              locale: locale,
              seen_unique: seen_unique
            )
            yield record, row_errors, line_num, false
          end
        end
      end

      def collect_source_rows(reader, target_sheet, source_rows)
        return unless source_rows

        reader.each_row(
          target_sheet,
          coerce_integers: true,
          skip_empty: false,
          expand_merged: @config.expand_merged,
          preserve_leading_empty: true
        ) do |raw_row|
          source_rows << raw_row
        end
      end

      def resolve_sheet_display_name(reader, target_sheet)
        return target_sheet if target_sheet.is_a?(String)
        return reader.sheet_names[target_sheet] if target_sheet.is_a?(Integer)

        reader.sheet_names.first || @config.sheet_name || "Sheet1"
      end

      def build_unique_trackers
        @columns.each_with_object({}) do |col, acc|
          acc[col.name] = {} if col.unique
        end
      end

      def resolve_target_sheet(reader, sheet, strict_sheet: false)
        return sheet unless sheet.nil? && @config.sheet_name

        matched = reader.sheet_names.find { |name| name == @config.sheet_name } ||
                  reader.sheet_names.find { |name| name.casecmp?(@config.sheet_name) }
        if matched.nil? && strict_sheet
          raise Error, "sheet #{@config.sheet_name.inspect} not found (available: #{reader.sheet_names.inspect})"
        end

        matched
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

      def parse_and_validate_row(raw_row, row_idx, col_map, locale:, seen_unique:)
        record = {}
        row_errors = []

        @columns.each do |col|
          col_idx = col_map[col.name]
          raw_val = col_idx.nil? ? nil : raw_row[col_idx]

          if raw_val.is_a?(ErrorValue)
            params = { error: raw_val.code }
            row_errors << Issue.new(
              row: row_idx,
              col: col_idx || -1,
              column: col.name,
              value: raw_val,
              code: :formula_error,
              params: params,
              message: Messages.format(:formula_error, locale: locale, **params)
            )
            next
          end

          coerced, err_code = Coercer.coerce_value_with_code(raw_val, col)
          if err_code
            row_errors << Issue.new(
              row: row_idx,
              col: col_idx || -1,
              column: col.name,
              value: raw_val,
              code: err_code,
              params: {},
              message: Messages.format(err_code, locale: locale)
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
                code: :required,
                params: {},
                message: Messages.format(:required, locale: locale)
              )
              next
            end
            default_val = col.default.respond_to?(:call) ? col.default.call : col.default
            unless default_val.nil?
              coerced, default_err = Coercer.coerce_value_with_code(default_val, col)
              if default_err
                row_errors << Issue.new(
                  row: row_idx,
                  col: col_idx || -1,
                  column: col.name,
                  value: default_val,
                  code: default_err,
                  params: {},
                  message: Messages.format(default_err, locale: locale)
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
          Coercer.validate_constraints(val, col, record).each do |code, params, custom_msg|
            msg = custom_msg || Messages.format(code, locale: locale, **params)
            row_errors << Issue.new(
              row: row_idx,
              col: col_idx,
              column: col.name,
              value: val,
              code: code,
              params: params,
              message: msg
            )
          end

          if col.unique
            tracker = seen_unique[col.name]
            key = col.unique == :case_insensitive && val.is_a?(String) ? val.downcase : val
            if tracker.key?(key)
              params = { first_row: tracker[key] }
              row_errors << Issue.new(
                row: row_idx,
                col: col_idx,
                column: col.name,
                value: val,
                code: :duplicate,
                params: params,
                message: Messages.format(:duplicate, locale: locale, **params)
              )
            else
              tracker[key] = row_idx + 1
            end
          end
        end

        [record, row_errors]
      end
    end
    private_constant :Importer
  end
end
