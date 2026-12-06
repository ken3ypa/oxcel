# frozen_string_literal: true

require_relative "../oxcel"

module Oxcel
  module Compat
    # Drop-in migration adapter for the `roo` gem backed by Oxcel's Rust reader.
    #
    #   require "oxcel/compat/roo"
    #
    #   xlsx  = Oxcel::Compat::Roo::Excelx.new("orders.xlsx")
    #   sheet = xlsx.sheet(0)
    #   sheet.row(1) # 1-indexed, just like Roo
    #   sheet.each_row_streaming(offset: 1) { |cells| p cells.map(&:value) }
    module Roo
      # Lightweight Roo-compatible cell wrapper returned by `each_row_streaming`.
      class Cell
        attr_reader :value, :coordinate

        def initialize(value, coordinate: nil)
          @value = value
          @coordinate = coordinate
        end

        def empty?
          @value.nil? || @value == ""
        end

        def to_s
          @value.to_s
        end

        def ==(other)
          other.is_a?(Cell) ? @value == other.value : @value == other
        end

        def eql?(other)
          other.is_a?(Cell) && @value.eql?(other.value)
        end

        def hash
          [Cell, @value].hash
        end
      end

      # 1-indexed worksheet view matching Roo's core reading API.
      class Sheet
        attr_reader :name

        def initialize(reader, name, coerce_integers: true, expand_merged: false)
          @reader = reader
          @name = name
          @coerce_integers = coerce_integers
          @expand_merged = !!expand_merged
          @rows = nil
        end

        def first_row
          rows = loaded_rows
          idx = rows.index { |row| row.any? { |cell| !cell.nil? } }
          idx ? idx + 1 : nil
        end

        def last_row
          rows = loaded_rows
          idx = rows.rindex { |row| row.any? { |cell| !cell.nil? } }
          idx ? idx + 1 : nil
        end

        def first_column
          rows = loaded_rows
          min_col = nil
          rows.each do |row|
            idx = row.index { |cell| !cell.nil? }
            next if idx.nil?

            min_col = idx if min_col.nil? || idx < min_col
          end
          min_col ? min_col + 1 : nil
        end

        def last_column
          rows = loaded_rows
          max_col = nil
          rows.each do |row|
            idx = row.rindex { |cell| !cell.nil? }
            next if idx.nil?

            max_col = idx if max_col.nil? || idx > max_col
          end
          max_col ? max_col + 1 : nil
        end

        def row(row_number)
          unless row_number.is_a?(Integer) && row_number >= 1
            raise ArgumentError, "row_number must be an Integer >= 1"
          end

          raw = loaded_rows[row_number - 1]
          return [] if raw.nil?

          out = raw.dup
          width = last_column || 0
          out.fill(nil, out.size...width) if out.size < width
          out
        end

        def cell(row_number, col)
          unless row_number.is_a?(Integer) && row_number >= 1
            raise ArgumentError, "row_number must be an Integer >= 1"
          end

          col_index = resolve_column_index(col)
          row_values = loaded_rows[row_number - 1]
          row_values ? row_values[col_index] : nil
        end

        def each_row_streaming(offset: 0, max_rows: nil, pad_cells: false)
          unless offset.is_a?(Integer) && offset >= 0
            raise ArgumentError, "offset must be an Integer >= 0"
          end
          unless max_rows.nil? || (max_rows.is_a?(Integer) && max_rows >= 0)
            raise ArgumentError, "max_rows must be an Integer >= 0 or nil"
          end

          unless block_given?
            return enum_for(:each_row_streaming, offset: offset, max_rows: max_rows, pad_cells: pad_cells)
          end

          return nil if max_rows == 0

          target_width = 0
          if pad_cells
            @reader.each_row(
              @name,
              coerce_integers: @coerce_integers,
              expand_merged: @expand_merged,
              preserve_leading_empty: true
            ) do |raw_row|
              target_width = raw_row.size if raw_row.size > target_width
            end
          end

          row_num = 0
          yielded = 0
          @reader.each_row(
            @name,
            coerce_integers: @coerce_integers,
            expand_merged: @expand_merged,
            preserve_leading_empty: true
          ) do |raw_row|
            row_num += 1
            target_width = raw_row.size if pad_cells && raw_row.size > target_width
            next if row_num <= offset
            break if max_rows && yielded >= max_rows

            width = pad_cells ? target_width : raw_row.size
            cells = Array.new(width) do |col_idx|
              Cell.new(raw_row[col_idx], coordinate: [row_num, col_idx + 1])
            end
            yield cells
            yielded += 1
          end
        end

        def parse(options = {})
          opts = options.dup
          clean = !!(opts.key?(:clean) ? opts.delete(:clean) : opts.delete("clean"))
          headers_opt = opts.key?(:headers) ? opts.delete(:headers) : opts.delete("headers")
          allow_missing = !!(opts.key?(:allow_missing_headers) ? opts.delete(:allow_missing_headers) : opts.delete("allow_missing_headers"))

          result = []
          if headers_opt.is_a?(Array) && opts.empty?
            header_names = headers_opt.map { |h| h.nil? ? "" : h.to_s }
            @reader.each_row(@name, coerce_integers: @coerce_integers, expand_merged: @expand_merged) do |raw_row|
              row = clean ? clean_row(raw_row) : raw_row
              hash = {}
              header_names.each_with_index { |k, i| hash[k] = row[i] }
              result << hash
            end
          elsif headers_opt == true && opts.empty?
            header_names = nil
            @reader.each_row(@name, coerce_integers: @coerce_integers, expand_merged: @expand_merged) do |raw_row|
              row = clean ? clean_row(raw_row) : raw_row
              if header_names.nil?
                header_names = row.map { |h| h.nil? ? "" : h.to_s }
              end
              hash = {}
              header_names.each_with_index { |k, i| hash[k] = row[i] }
              result << hash
            end
          elsif !opts.empty?
            all_rows = []
            @reader.each_row(@name, coerce_integers: @coerce_integers, expand_merged: @expand_merged) do |raw_row|
              all_rows << (clean ? clean_row(raw_row) : raw_row)
            end
            return result if all_rows.empty?

            header_idx = nil
            col_map = nil
            all_rows.each_with_index do |row, idx|
              candidate = try_match_header_spec(row, opts)
              if candidate
                header_idx = idx
                col_map = candidate
                break
              end
            end

            if col_map.nil?
              if allow_missing
                best_idx = 0
                best_map = match_header_spec(all_rows[0], opts, allow_missing: true)
                best_score = best_map.values.count { |v| !v.nil? }
                all_rows.each_with_index do |row, idx|
                  next if idx == 0

                  candidate = match_header_spec(row, opts, allow_missing: true)
                  score = candidate.values.count { |v| !v.nil? }
                  if score > best_score
                    best_score = score
                    best_idx = idx
                    best_map = candidate
                  end
                end
                header_idx = best_idx
                col_map = best_map
              else
                match_header_spec(all_rows[0], opts, allow_missing: false)
              end
            end

            start_idx = headers_opt == true ? header_idx : header_idx + 1
            all_rows[start_idx..]&.each do |row|
              hash = {}
              col_map.each { |key, idx| hash[key] = idx.nil? ? nil : row[idx] }
              result << hash
            end
          else
            @reader.each_row(@name, coerce_integers: @coerce_integers, expand_merged: @expand_merged) do |raw_row|
              result << (clean ? clean_row(raw_row) : raw_row)
            end
          end
          result
        end

        def each(headers = nil, &block)
          return enum_for(:each, headers) unless block_given?

          if headers.is_a?(Hash)
            parse(headers).each(&block)
            nil
          else
            @reader.each_row(@name, coerce_integers: @coerce_integers, expand_merged: @expand_merged, &block)
          end
        end

        private

        def loaded_rows
          raise Oxcel::ClosedWorkbookError, "reader already closed" if @reader.closed?

          @rows ||= @reader.each_row(
            @name,
            coerce_integers: @coerce_integers,
            expand_merged: @expand_merged,
            preserve_leading_empty: true
          ).to_a
        end

        def clean_row(row)
          row.map { |v| v.is_a?(String) ? v.gsub(/\A[[:space:]]+|[[:space:]]+\z/, "") : v }
        end

        def try_match_header_spec(header_row, spec)
          matched = {}
          spec.each do |key, matcher|
            idx = header_row.index do |cell|
              s = cell.nil? ? "" : cell.to_s
              matcher.is_a?(Regexp) ? matcher.match?(s) : s == matcher.to_s
            end
            return nil if idx.nil?

            matched[key] = idx
          end
          matched
        end

        def match_header_spec(header_row, spec, allow_missing: false)
          spec.each_with_object({}) do |(key, matcher), acc|
            idx = header_row.index do |cell|
              s = cell.nil? ? "" : cell.to_s
              matcher.is_a?(Regexp) ? matcher.match?(s) : s == matcher.to_s
            end
            if idx.nil? && !allow_missing
              raise ArgumentError, "header #{matcher.inspect} not found in #{header_row.inspect}"
            end

            acc[key] = idx
          end
        end

        def resolve_column_index(col)
          case col
          when Integer
            raise ArgumentError, "column must be >= 1" if col < 1

            col - 1
          when String, Symbol
            Oxcel::A1.letters_to_col(col)
          else
            raise ArgumentError, "column must be an Integer or column letter String"
          end
        end
      end

      # Roo::Excelx-compatible workbook entry point.
      class Excelx
        attr_reader :default_sheet

        def initialize(path_or_io, file_warning: :ignore, extension: nil, password: nil, coerce_integers: true, expand_merged: false)
          _ = file_warning
          normalized_ext = extension.nil? ? nil : extension.to_s.strip.delete_prefix(".").downcase
          normalized_ext = nil if normalized_ext&.empty?
          @reader = Oxcel::Reader.new(path_or_io, format: normalized_ext, password: password)
          @coerce_integers = coerce_integers
          @expand_merged = !!expand_merged
          @sheets_cache = {}
          @default_sheet = @reader.sheet_names.first
        end

        def sheets
          @reader.sheet_names
        end

        def default_sheet=(name)
          unless sheets.include?(name.to_s)
            raise RangeError, "sheet #{name.inspect} not found"
          end

          @default_sheet = name.to_s
        end

        def sheet(index_or_name)
          resolved = case index_or_name
                     when Integer
                       sheets.fetch(index_or_name)
                     else
                       name = index_or_name.to_s
                       raise RangeError, "sheet #{name.inspect} not found" unless sheets.include?(name)

                       name
                     end
          @sheets_cache[resolved] ||= Sheet.new(
            @reader,
            resolved,
            coerce_integers: @coerce_integers,
            expand_merged: @expand_merged
          )
        end

        def first_row
          current_sheet.first_row
        end

        def last_row
          current_sheet.last_row
        end

        def first_column
          current_sheet.first_column
        end

        def last_column
          current_sheet.last_column
        end

        def row(row_number)
          current_sheet.row(row_number)
        end

        def cell(row_number, col)
          current_sheet.cell(row_number, col)
        end

        def each_row_streaming(offset: 0, max_rows: nil, pad_cells: false, &block)
          current_sheet.each_row_streaming(offset: offset, max_rows: max_rows, pad_cells: pad_cells, &block)
        end

        def parse(options = {})
          current_sheet.parse(options)
        end

        def each(headers = nil, &block)
          current_sheet.each(headers, &block)
        end

        def close
          @reader.close
          @sheets_cache.clear
          nil
        end

        private

        def current_sheet
          raise RangeError, "workbook has no sheets" if @default_sheet.nil?

          sheet(@default_sheet)
        end
      end

      # Roo::Spreadsheet-compatible factory (`Oxcel::Compat::Roo::Spreadsheet.open(path)`).
      module Spreadsheet
        module_function

        def open(path_or_io, options = {})
          ext = options[:extension] || options["extension"]
          password = options[:password] || options["password"]
          expand_merged = options[:expand_merged] || options["expand_merged"] || false
          coerce_integers = if options.key?(:coerce_integers)
                              options[:coerce_integers]
                            elsif options.key?("coerce_integers")
                              options["coerce_integers"]
                            else
                              true
                            end
          workbook = Excelx.new(
            path_or_io,
            extension: ext,
            password: password,
            coerce_integers: coerce_integers,
            expand_merged: expand_merged
          )
          return workbook unless block_given?

          begin
            yield workbook
          ensure
            workbook.close
          end
        end
      end
    end
  end
end
