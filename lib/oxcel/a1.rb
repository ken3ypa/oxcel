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
    module_function

    def col_to_letters(index)
      raise ArgumentError, "column index must be an Integer >= 0" unless index.is_a?(Integer) && index >= 0

      letters = +""
      n = index + 1
      while n > 0
        n, rem = (n - 1).divmod(26)
        letters.prepend((65 + rem).chr)
      end
      letters
    end

    def letters_to_col(letters)
      s = letters.to_s.strip.upcase
      raise ArgumentError, "invalid column letter: #{letters.inspect}" unless s.match?(/\A[A-Z]+\z/)

      idx = 0
      s.each_byte { |b| idx = idx * 26 + (b - 64) }
      idx - 1
    end

    def format_cell(row, col)
      raise ArgumentError, "row must be an Integer >= 0" unless row.is_a?(Integer) && row >= 0

      "#{col_to_letters(col)}#{row + 1}"
    end

    def parse_cell(ref)
      m = /\A\$?([A-Za-z]+)\$?(\d+)\z/.match(ref.to_s.strip)
      raise ArgumentError, "invalid A1 cell reference: #{ref.inspect}" unless m

      row = m[2].to_i - 1
      raise ArgumentError, "row must be >= 1 in #{ref.inspect}" if row < 0

      [row, letters_to_col(m[1])]
    end

    def parse_range(range_str)
      parts = range_str.to_s.split(":")
      if parts.size == 1
        r, c = parse_cell(parts[0])
        [r, c, r, c]
      elsif parts.size == 2
        r1, c1 = parse_cell(parts[0])
        r2, c2 = parse_cell(parts[1])
        [r1, c1, r2, c2]
      else
        raise ArgumentError, "invalid A1 range: #{range_str.inspect}"
      end
    end
  end
end
