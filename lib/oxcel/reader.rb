# frozen_string_literal: true

module Oxcel
  # High-level workbook reader powered by Rust's calamine (.xlsx, .xlsm, .xlsb, .xls, .ods).
  # Uses true O(1) streaming XML reading for .xlsx via `each` / `each_row` / `each_hash`.
  class Reader
    include Enumerable

    attr_reader :path

    def self.from_bytes(bytes, format: nil, password: nil, max_uncompressed_size: nil)
      raise TypeError, "bytes must be a String" unless bytes.is_a?(String)
      raise TypeError, "password must be a String or nil" unless password.nil? || password.is_a?(String)

      limit = resolve_max_uncompressed_size(max_uncompressed_size)
      obj = allocate
      obj.send(:initialize_from_native, NativeReader.open_bytes(bytes.b, format&.to_s, password, limit), nil)
      obj
    end

    def self.resolve_max_uncompressed_size(value)
      return Oxcel.config.max_uncompressed_size if value.nil?

      Configuration.normalize_max_uncompressed_size(value)
    end
    private_class_method :resolve_max_uncompressed_size

    def initialize(path_or_io, format: nil, password: nil, max_uncompressed_size: nil)
      raise TypeError, "Oxcel::Reader cannot be passed as a path or IO" if path_or_io.is_a?(Reader)
      raise TypeError, "password must be a String or nil" unless password.nil? || password.is_a?(String)

      limit = self.class.send(:resolve_max_uncompressed_size, max_uncompressed_size)
      fmt = format&.to_s
      kind, payload = Input.resolve_source(path_or_io)
      if kind == :bytes
        initialize_from_native(NativeReader.open_bytes(payload, fmt, password, limit), nil)
      else
        initialize_from_native(NativeReader.open(payload, fmt, password, limit), payload)
      end
    end

    def initialize_copy(_other)
      raise TypeError, "Oxcel::Reader cannot be duplicated"
    end

    # Releases the underlying file handle / memory buffer immediately (idempotent).
    def close
      @native.close
      nil
    end

    def closed?
      @native.closed?
    end

    def sheet_names
      @native.sheet_names
    end

    # Returns Array of { name: String, visibility: :visible|:hidden|:very_hidden, type: :worksheet|... }
    def sheets_metadata
      @native.sheets_metadata
    end

    def dimensions(sheet = nil)
      @native.dimensions(resolve_sheet(sheet))
    end

    # Returns Array of [first_row, first_col, last_row, last_col] (0-indexed) for .xlsx merged ranges
    def merged_regions(sheet = nil)
      @native.merged_regions(resolve_sheet(sheet))
    end

    # Returns Hash of { [row, col] => formula_string } (0-indexed coordinates)
    def formulas(sheet = nil)
      @native.formulas(resolve_sheet(sheet))
    end

    def column_formats(sheet = nil)
      @native.column_formats(resolve_sheet(sheet))
    end

    def cell_formats(sheet = nil)
      @native.cell_formats(resolve_sheet(sheet))
    end

    def read(sheet = nil, coerce_integers: nil, expand_merged: false)
      coerce = resolve_coerce_integers(coerce_integers)
      @native.read_sheet(resolve_sheet(sheet), coerce, !!expand_merged)
    end

    # True O(1) streaming row iterator for .xlsx / .xlsb (supports lazy Enumerator like `.first(10)`)
    def each_row(
      sheet = nil,
      coerce_integers: nil,
      skip_empty: false,
      expand_merged: false,
      preserve_leading_empty: false,
      pad_to: nil,
      max_rows: nil,
      &block
    )
      unless pad_to.nil? || (pad_to.is_a?(Integer) && pad_to >= 0)
        raise ArgumentError, "pad_to must be an Integer >= 0 or nil"
      end
      unless max_rows.nil? || (max_rows.is_a?(Integer) && max_rows >= 0)
        raise ArgumentError, "max_rows must be an Integer >= 0 or nil"
      end

      coerce = resolve_coerce_integers(coerce_integers)
      unless block
        return enum_for(
          :each_row,
          sheet,
          coerce_integers: coerce,
          skip_empty: skip_empty,
          expand_merged: expand_merged,
          preserve_leading_empty: preserve_leading_empty,
          pad_to: pad_to,
          max_rows: max_rows
        )
      end

      resolved_sheet = resolve_sheet(sheet)
      if pad_to.nil? && max_rows.nil?
        @native.each_row(
          resolved_sheet,
          coerce,
          !!skip_empty,
          !!expand_merged,
          !!preserve_leading_empty,
          &block
        )
      else
        seen = 0
        @native.each_row(
          resolved_sheet,
          coerce,
          !!skip_empty,
          !!expand_merged,
          !!preserve_leading_empty
        ) do |row|
          if !max_rows.nil? && (seen += 1) > max_rows
            raise RowLimitError, "sheet #{resolved_sheet.inspect} exceeds max_rows limit (#{max_rows})"
          end

          row.fill(nil, row.length...pad_to) if !pad_to.nil? && row.length < pad_to
          block.call(row)
        end
      end
    end
    alias each each_row

    def to_csv(
      sheet = nil,
      io: nil,
      coerce_integers: true,
      skip_empty: false,
      expand_merged: false,
      preserve_leading_empty: false,
      pad_to: nil,
      separator: ",",
      time_format: nil,
      format_cell: nil
    )
      require "csv"
      require "time" if time_format == :iso8601

      if !format_cell.nil? && !format_cell.respond_to?(:call)
        raise ArgumentError, "format_cell must respond to #call or be nil"
      end
      unless time_format.nil? || time_format == :iso8601 || time_format.is_a?(String)
        raise ArgumentError, "time_format must be :iso8601, a strftime String, or nil"
      end

      resolved_pad =
        if pad_to == :auto
          max_cols = 0
          each_row(
            sheet,
            coerce_integers: false,
            skip_empty: skip_empty,
            expand_merged: expand_merged,
            preserve_leading_empty: preserve_leading_empty
          ) do |row|
            max_cols = row.length if row.length > max_cols
          end
          max_cols
        elsif pad_to.nil? || (pad_to.is_a?(Integer) && pad_to >= 0)
          pad_to
        else
          raise ArgumentError, "pad_to must be :auto, an Integer >= 0, or nil"
        end

      target = io || +""
      each_row(
        sheet,
        coerce_integers: coerce_integers,
        skip_empty: skip_empty,
        expand_merged: expand_merged,
        preserve_leading_empty: preserve_leading_empty,
        pad_to: resolved_pad
      ) do |row|
        formatted = row.map do |cell|
          if format_cell
            format_cell.call(cell)
          else
            format_csv_cell(cell, time_format)
          end
        end
        line = CSV.generate_line(formatted, col_sep: separator)
        if target.respond_to?(:write)
          target.write(line)
        else
          target << line
        end
      end
      target
    end

    def each_hash(
      sheet = nil,
      headers: nil,
      coerce_integers: nil,
      symbolize_keys: false,
      skip_empty: true,
      expand_merged: false,
      duplicate_headers: nil,
      strict: false,
      max_rows: nil,
      &block
    )
      unless headers.nil? || headers.is_a?(Array)
        raise ArgumentError, "headers must be an Array or nil"
      end
      unless max_rows.nil? || (max_rows.is_a?(Integer) && max_rows >= 0)
        raise ArgumentError, "max_rows must be an Integer >= 0 or nil"
      end

      dup_policy = resolve_duplicate_headers(duplicate_headers, strict)
      coerce = resolve_coerce_integers(coerce_integers)
      unless block
        return enum_for(
          :each_hash,
          sheet,
          headers: headers,
          coerce_integers: coerce,
          symbolize_keys: symbolize_keys,
          skip_empty: skip_empty,
          expand_merged: expand_merged,
          duplicate_headers: dup_policy,
          strict: strict,
          max_rows: max_rows
        )
      end

      header_row = headers&.map do |h|
        s = h.nil? ? "" : h.to_s
        symbolize_keys ? s.to_sym : s
      end
      validate_duplicate_headers!(header_row) if header_row && dup_policy == :raise

      yielded = 0
      each_row(sheet, coerce_integers: coerce, skip_empty: skip_empty, expand_merged: expand_merged) do |row|
        if header_row.nil?
          header_row = row.map do |h|
            s = h.nil? ? "" : h.to_s
            symbolize_keys ? s.to_sym : s
          end
          validate_duplicate_headers!(header_row) if dup_policy == :raise
          next
        end
        if !max_rows.nil? && (yielded += 1) > max_rows
          raise RowLimitError, "sheet exceeds max_rows limit (#{max_rows})"
        end

        hash = {}
        header_row.each_with_index do |key, idx|
          hash[key] = row[idx]
        end
        block.call(hash)
      end
    end

    def inspect
      state = closed? ? " (closed)" : ""
      source = @path ? "path=#{@path.inspect} " : ""
      "#<#{self.class.name} #{source}sheets=#{sheet_names.inspect}#{state}>"
    end

    private

    def initialize_from_native(native, path)
      @native = native
      @path = path
    end

    def resolve_coerce_integers(flag)
      flag.nil? ? !!Oxcel.config.coerce_integers : !!flag
    end

    def resolve_duplicate_headers(policy, strict)
      if policy.nil?
        strict ? :raise : Oxcel.config.duplicate_headers
      else
        Configuration.normalize_duplicate_headers(policy)
      end
    end

    def validate_duplicate_headers!(header_row)
      seen = {}
      header_row.each do |key|
        str = key.to_s
        next if str.empty?

        if seen.key?(key)
          raise DuplicateHeaderError, "duplicate header #{key.inspect} detected"
        end
        seen[key] = true
      end
    end

    def format_csv_cell(cell, time_format)
      return cell.code if cell.is_a?(ErrorValue)

      if cell.is_a?(Time) && !time_format.nil?
        return time_format == :iso8601 ? cell.iso8601 : cell.strftime(time_format)
      end

      cell
    end

    def resolve_sheet(sheet)
      raise ClosedWorkbookError, "reader already closed" if closed?

      case sheet
      when nil
        sheet_names.first || raise(SheetNotFoundError, "workbook has no sheets")
      when Integer
        sheet_names.fetch(sheet) do
          raise SheetNotFoundError, "sheet index #{sheet} out of range (sheets: #{sheet_names.length})"
        end
      else
        sheet.to_s
      end
    end
  end
end
