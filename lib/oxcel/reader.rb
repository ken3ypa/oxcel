# frozen_string_literal: true

module Oxcel
  # High-level workbook reader powered by Rust's calamine (.xlsx, .xlsm, .xlsb, .xls, .ods).
  # Uses true O(1) streaming XML reading for .xlsx via `each` / `each_row` / `each_hash`.
  class Reader
    include Enumerable

    attr_reader :path

    def self.from_bytes(bytes, format: nil, password: nil)
      raise TypeError, "bytes must be a String" unless bytes.is_a?(String)
      raise TypeError, "password must be a String or nil" unless password.nil? || password.is_a?(String)

      obj = allocate
      obj.send(:initialize_from_native, NativeReader.open_bytes(bytes.b, format&.to_s, password), nil)
      obj
    end

    def initialize(path_or_io, format: nil, password: nil)
      raise TypeError, "Oxcel::Reader cannot be passed as a path or IO" if path_or_io.is_a?(Reader)
      raise TypeError, "password must be a String or nil" unless password.nil? || password.is_a?(String)
      raise IOError, "closed stream" if path_or_io.respond_to?(:closed?) && path_or_io.closed?

      fmt = format&.to_s
      pw = password
      if path_or_io.respond_to?(:to_path) && !path_or_io.is_a?(String)
        raw_path = path_or_io.to_path
        p = raw_path&.to_s
        if p && !p.empty? && (!path_or_io.respond_to?(:read) || File.exist?(p))
          path_or_io.flush if path_or_io.respond_to?(:flush)
          initialize_from_native(NativeReader.open(p, fmt, pw), p)
        elsif path_or_io.respond_to?(:read)
          data = path_or_io.read
          raise FileError, "IO stream returned nil" unless data.is_a?(String)

          initialize_from_native(NativeReader.open_bytes(data.b, fmt, pw), nil)
        else
          initialize_from_native(NativeReader.open(p.to_s, fmt, pw), p.to_s)
        end
      elsif path_or_io.respond_to?(:read)
        data = path_or_io.read
        raise FileError, "IO stream returned nil" unless data.is_a?(String)

        initialize_from_native(NativeReader.open_bytes(data.b, fmt, pw), nil)
      else
        p = path_or_io.to_s
        initialize_from_native(NativeReader.open(p, fmt, pw), p)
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

    def read(sheet = nil, coerce_integers: nil, expand_merged: false)
      coerce = resolve_coerce_integers(coerce_integers)
      @native.read_sheet(resolve_sheet(sheet), coerce, !!expand_merged)
    end

    # True O(1) streaming row iterator for .xlsx / .xlsb (supports lazy Enumerator like `.first(10)`)
    def each_row(sheet = nil, coerce_integers: nil, skip_empty: false, expand_merged: false, preserve_leading_empty: false, &block)
      coerce = resolve_coerce_integers(coerce_integers)
      unless block_given?
        return enum_for(
          :each_row,
          sheet,
          coerce_integers: coerce,
          skip_empty: skip_empty,
          expand_merged: expand_merged,
          preserve_leading_empty: preserve_leading_empty
        )
      end

      @native.each_row(
        resolve_sheet(sheet),
        coerce,
        !!skip_empty,
        !!expand_merged,
        !!preserve_leading_empty,
        &block
      )
    end
    alias each each_row

    def each_hash(sheet = nil, headers: nil, coerce_integers: nil, symbolize_keys: false, skip_empty: true, expand_merged: false)
      unless headers.nil? || headers.is_a?(Array)
        raise ArgumentError, "headers must be an Array or nil"
      end

      coerce = resolve_coerce_integers(coerce_integers)
      unless block_given?
        return enum_for(
          :each_hash,
          sheet,
          headers: headers,
          coerce_integers: coerce,
          symbolize_keys: symbolize_keys,
          skip_empty: skip_empty,
          expand_merged: expand_merged
        )
      end

      header_row = headers&.map do |h|
        s = h.nil? ? "" : h.to_s
        symbolize_keys ? s.to_sym : s
      end
      each_row(sheet, coerce_integers: coerce, skip_empty: skip_empty, expand_merged: expand_merged) do |row|
        if header_row.nil?
          header_row = row.map do |h|
            s = h.nil? ? "" : h.to_s
            symbolize_keys ? s.to_sym : s
          end
          next
        end
        hash = {}
        header_row.each_with_index do |key, idx|
          hash[key] = row[idx]
        end
        yield hash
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

    def resolve_sheet(sheet)
      raise ClosedWorkbookError, "reader already closed" if closed?

      case sheet
      when nil
        sheet_names.first || raise(ArgumentError, "workbook has no sheets")
      when Integer
        sheet_names.fetch(sheet)
      else
        sheet.to_s
      end
    end
  end
end
