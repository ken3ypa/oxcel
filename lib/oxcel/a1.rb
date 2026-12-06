# frozen_string_literal: true

module Oxcel
  # Excel A1-notation coordinate helpers (0-indexed internally).
  #
  #   Oxcel::A1.col_to_letters(0)       # => "A"
  #   Oxcel::A1.col_to_letters(27)      # => "AB"
  #   Oxcel::A1.letters_to_col("AB")    # => 27
  #   Oxcel::A1.format_cell(0, 0)       # => "A1"
  #   Oxcel::A1.parse_cell("B3")        # => [2, 1]
  #   Oxcel::A1.parse_range("A1:D10")   # => [0, 0, 9, 3]
  module A1
    MAX_ROWS = 1_048_576
    MAX_COLUMNS = 16_384
    MAX_ROW_INDEX = MAX_ROWS - 1
    MAX_COLUMN_INDEX = MAX_COLUMNS - 1

    module_function

    def col_to_letters(index)
      raise ArgumentError, "column index must be an Integer in 0..#{MAX_COLUMN_INDEX}" unless index.is_a?(Integer) && index >= 0 && index < MAX_COLUMNS

      letters = +""
      n = index + 1
      while n > 0
        n, rem = (n - 1).divmod(26)
        letters.prepend((65 + rem).chr)
      end
      letters
    end

    def letters_to_col(letters)
      s = encode_ascii_compat(letters.to_s).strip.upcase
      raise ArgumentError, "invalid column letter: #{letters.inspect}" unless s.match?(/\A[A-Z]+\z/)

      idx = 0
      s.each_byte { |b| idx = idx * 26 + (b - 64) }
      col = idx - 1
      raise ArgumentError, "column letter out of Excel bounds: #{letters.inspect}" if col >= MAX_COLUMNS

      col
    end

    def format_cell(row, col)
      raise ArgumentError, "row must be an Integer in 0..#{MAX_ROW_INDEX}" unless row.is_a?(Integer) && row >= 0 && row < MAX_ROWS

      "#{col_to_letters(col)}#{row + 1}"
    end

    def parse_cell(ref)
      raw = encode_ascii_compat(ref.to_s).strip
      m = /\A\$?([A-Za-z]+)\$?([1-9]\d*)\z/.match(raw)
      raise ArgumentError, "invalid A1 cell reference: #{ref.inspect}" unless m

      row = m[2].to_i - 1
      col = letters_to_col(m[1])
      if row < 0 || row >= MAX_ROWS || col >= MAX_COLUMNS
        raise ArgumentError, "A1 cell reference out of Excel bounds: #{ref.inspect}"
      end

      [row, col]
    end

    def parse_range(range_str)
      parts = encode_ascii_compat(range_str.to_s).split(":", -1)
      if parts.size == 1
        r, c = parse_cell(parts[0])
        [r, c, r, c]
      elsif parts.size == 2
        r1, c1 = parse_cell(parts[0])
        r2, c2 = parse_cell(parts[1])
        [r1 <= r2 ? r1 : r2, c1 <= c2 ? c1 : c2, r1 <= r2 ? r2 : r1, c1 <= c2 ? c2 : c1]
      else
        raise ArgumentError, "invalid A1 range: #{range_str.inspect}"
      end
    end

    def encode_ascii_compat(str)
      return str if str.encoding.ascii_compatible?

      str.encode(Encoding::UTF_8)
    rescue EncodingError
      raise ArgumentError, "invalid encoding in A1 reference"
    end
    private_class_method :encode_ascii_compat
  end
end
