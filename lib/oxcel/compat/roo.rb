# frozen_string_literal: true

require_relative "../../oxcel"

module Oxcel
  module Compat
    # Drop-in migration adapter for the `roo` gem backed by Oxcel's Rust reader.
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

        def each_row_streaming(offset: 0, max_rows: nil, pad_cells: false, &block)
          unless offset.is_a?(Integer) && offset >= 0
            raise ArgumentError, "offset must be an Integer >= 0"
          end
          unless max_rows.nil? || (max_rows.is_a?(Integer) && max_rows >= 0)
            raise ArgumentError, "max_rows must be an Integer >= 0 or nil"
          end

          unless block
            return enum_for(:each_row_streaming, offset: offset, max_rows: max_rows, pad_cells: pad_cells)
          end

          return nil if max_rows == 0

          target_width = pad_cells ? measure_max_row_width : 0

          row_num = 0
          yielded = 0
          @reader.each_row(
            @name,
            coerce_integers: @coerce_integers,
            expand_merged: @expand_merged,
            preserve_leading_empty: true
          ) do |raw_row|
            row_num += 1
            next if row_num <= offset
            break if max_rows && yielded >= max_rows

            width = pad_cells ? target_width : raw_row.size
            cells = Array.new(width) do |col_idx|
              Cell.new(raw_row[col_idx], coordinate: [row_num, col_idx + 1])
            end
            block.call(cells)
            yielded += 1
          end
        end

        def parse(options = {}, **kwargs)
          opts = kwargs.empty? ? options.dup : options.merge(kwargs)
          clean = !!(opts.key?(:clean) ? opts.delete(:clean) : opts.delete("clean"))
          headers_opt = opts.key?(:headers) ? opts.delete(:headers) : opts.delete("headers")
          allow_missing = !!(opts.key?(:allow_missing_headers) ? opts.delete(:allow_missing_headers) : opts.delete("allow_missing_headers"))

          if headers_opt.is_a?(Array) && opts.empty?
            parse_with_explicit_headers(headers_opt, clean: clean)
          elsif headers_opt == true && opts.empty?
            parse_with_first_row_headers(clean: clean)
          elsif !opts.empty?
            parse_with_header_spec(opts, headers_opt: headers_opt, clean: clean, allow_missing: allow_missing)
          else
            parse_raw_rows(clean: clean)
          end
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

        def to_csv(separator = ",")
          @reader.to_csv(
            @name,
            coerce_integers: @coerce_integers,
            expand_merged: @expand_merged,
            separator: separator
          )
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

        def measure_max_row_width
          max_width = 0
          @reader.each_row(
            @name,
            coerce_integers: @coerce_integers,
            expand_merged: @expand_merged,
            preserve_leading_empty: true
          ) do |raw_row|
            max_width = raw_row.size if raw_row.size > max_width
          end
          max_width
        end

        def parse_with_explicit_headers(headers_opt, clean:)
          header_names = headers_opt.map { |h| h.nil? ? "" : h.to_s }
          result = []
          @reader.each_row(@name, coerce_integers: @coerce_integers, expand_merged: @expand_merged, preserve_leading_empty: true) do |raw_row|
            row = clean ? clean_row(raw_row) : raw_row
            hash = {}
            header_names.each_with_index { |key, idx| hash[key] = row[idx] }
            result << hash
          end
          result
        end

        def parse_with_first_row_headers(clean:)
          header_names = nil
          result = []
          @reader.each_row(@name, coerce_integers: @coerce_integers, expand_merged: @expand_merged) do |raw_row|
            row = clean ? clean_row(raw_row) : raw_row
            header_names ||= row.map { |h| h.nil? ? "" : h.to_s }
            hash = {}
            header_names.each_with_index { |key, idx| hash[key] = row[idx] }
            result << hash
          end
          result
        end

        def parse_with_header_spec(spec, headers_opt:, clean:, allow_missing:)
          all_rows = parse_raw_rows(clean: clean)
          return [] if all_rows.empty?

          header_idx, col_map = find_header_mapping(all_rows, spec, allow_missing: allow_missing)
          start_idx = headers_opt == true ? header_idx : header_idx + 1
          result = []
          all_rows[start_idx..]&.each do |row|
            hash = {}
            col_map.each { |key, idx| hash[key] = idx.nil? ? nil : row[idx] }
            result << hash
          end
          result
        end

        def parse_raw_rows(clean:)
          result = []
          @reader.each_row(@name, coerce_integers: @coerce_integers, expand_merged: @expand_merged) do |raw_row|
            result << (clean ? clean_row(raw_row) : raw_row)
          end
          result
        end

        def find_header_mapping(all_rows, spec, allow_missing:)
          all_rows.each_with_index do |row, idx|
            candidate = match_header_spec(row, spec, require_all: true)
            return [idx, candidate] if candidate
          end

          unless allow_missing
            match_header_spec(all_rows[0], spec, raise_on_missing: true)
          end

          best_idx = 0
          best_map = match_header_spec(all_rows[0], spec)
          best_score = best_map.values.count { |v| !v.nil? }
          all_rows.each_with_index do |row, idx|
            next if idx == 0

            candidate = match_header_spec(row, spec)
            score = candidate.values.count { |v| !v.nil? }
            if score > best_score
              best_score = score
              best_idx = idx
              best_map = candidate
            end
          end
          [best_idx, best_map]
        end

        def clean_row(row)
          row.map { |v| v.is_a?(String) ? v.gsub(/\A[[:space:]]+|[[:space:]]+\z/, "") : v }
        end

        def find_header_index(header_row, matcher)
          header_row.index do |cell|
            text = cell.nil? ? "" : cell.to_s
            matcher.is_a?(Regexp) ? matcher.match?(text) : text == matcher.to_s
          end
        end

        def match_header_spec(header_row, spec, require_all: false, raise_on_missing: false)
          matched = {}
          spec.each do |key, matcher|
            idx = find_header_index(header_row, matcher)
            if idx.nil?
              return nil if require_all
              raise ArgumentError, "header #{matcher.inspect} not found in #{header_row.inspect}" if raise_on_missing
            end
            matched[key] = idx
          end
          matched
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

        def parse(options = {}, **kwargs)
          current_sheet.parse(options, **kwargs)
        end

        def each(headers = nil, &block)
          current_sheet.each(headers, &block)
        end

        def to_csv(sheet_name = nil, separator = ",")
          target = sheet_name.nil? ? current_sheet : sheet(sheet_name)
          target.to_csv(separator)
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

        def open(path_or_io, options = {}, **kwargs, &block)
          options = kwargs.empty? ? options : options.merge(kwargs)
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
          return workbook unless block

          begin
            block.call(workbook)
          ensure
            workbook.close
          end
        end
      end
    end
  end
end
