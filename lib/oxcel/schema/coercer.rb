# frozen_string_literal: true

require "bigdecimal"
require "date"
require "time"

module Oxcel
  module Schema
    module Coercer
      SUPPORTED_TYPES = %i[string integer float decimal date datetime boolean].freeze

      TRUE_STRINGS = %w[true 1 yes y on はい ○ ◯].freeze
      FALSE_STRINGS = %w[false 0 no n off いいえ ×].freeze

      INVISIBLE_CHAR_REGEX = /[\u200B\u200C\u2060\uFEFF]/

      JAPANESE_DATE_REGEX = /\A(\d{4})年(\d{1,2})月(\d{1,2})日(?:\s*[（(][月火水木金土日](?:曜(?:日)?)?[）)])?(?:[\s\u00A0\u3000]+(\d{1,2}):(\d{1,2})(?::(\d{1,2}))?)?\z/

      JAPANESE_ERAS = {
        "明治" => { offset: 1867, min: Date.new(1868, 9, 8), max: Date.new(1912, 7, 30) },
        "M" => { offset: 1867, min: Date.new(1868, 9, 8), max: Date.new(1912, 7, 30) },
        "大正" => { offset: 1911, min: Date.new(1912, 7, 30), max: Date.new(1926, 12, 25) },
        "T" => { offset: 1911, min: Date.new(1912, 7, 30), max: Date.new(1926, 12, 25) },
        "昭和" => { offset: 1925, min: Date.new(1926, 12, 25), max: Date.new(1989, 1, 7) },
        "S" => { offset: 1925, min: Date.new(1926, 12, 25), max: Date.new(1989, 1, 7) },
        "平成" => { offset: 1988, min: Date.new(1989, 1, 8), max: Date.new(2019, 4, 30) },
        "H" => { offset: 1988, min: Date.new(1989, 1, 8), max: Date.new(2019, 4, 30) },
        "令和" => { offset: 2018, min: Date.new(2019, 5, 1), max: nil },
        "R" => { offset: 2018, min: Date.new(2019, 5, 1), max: nil }
      }.freeze

      JAPANESE_ERA_KANJI_DATE_REGEX = /\A(令和|平成|昭和|大正|明治|[RrHhSsTtMm])[\s\u00A0\u3000]*(元|\d{1,2})[\s\u00A0\u3000]*年[\s\u00A0\u3000]*(\d{1,2})[\s\u00A0\u3000]*月[\s\u00A0\u3000]*(\d{1,2})[\s\u00A0\u3000]*日(?:\s*[（(][月火水木金土日](?:曜(?:日)?)?[）)])?(?:[\s\u00A0\u3000]+(\d{1,2}):(\d{1,2})(?::(\d{1,2}))?)?\z/
      JAPANESE_ERA_SHORT_DATE_REGEX = /\A(令和|平成|昭和|大正|明治|[RrHhSsTtMm])[\s\u00A0\u3000]*(元|\d{1,2})[.\/-](\d{1,2})[.\/-](\d{1,2})(?:\s*[（(][月火水木金土日](?:曜(?:日)?)?[）)])?(?:[\s\u00A0\u3000]+(\d{1,2}):(\d{1,2})(?::(\d{1,2}))?)?\z/

      module_function

      def coerce_value(raw_val, col)
        val, code = coerce_value_with_code(raw_val, col)
        [val, code ? Messages.format(code, locale: :en) : nil]
      end

      def coerce_value_with_code(raw_val, col)
        return [nil, nil] if raw_val.nil?

        val = raw_val
        if val.is_a?(String)
          val = to_hankaku(val) if col.normalize_zenkaku
          val = strip_whitespace(val) if col.strip
          return [nil, nil] if val.empty? || (col.type != :string && strip_whitespace(val).empty?)
        end

        case col.type
        when :string
          [val.to_s, nil]
        when :integer
          coerce_integer(val, col)
        when :float
          coerce_float(val, col)
        when :decimal
          coerce_decimal(val, col)
        when :date
          coerce_date(val)
        when :datetime
          coerce_datetime(val)
        when :boolean
          coerce_boolean(val)
        end
      end

      def coerce_bound_option(bound, col, label)
        return bound if col.type == :string

        if col.type == :date && bound.is_a?(Date) && !bound.is_a?(DateTime)
          return bound
        end
        if col.type == :datetime && (bound.is_a?(Time) || (bound.is_a?(Date) && !bound.is_a?(DateTime)))
          return bound
        end

        coerced, err = coerce_value(bound, col)
        if err
          raise ArgumentError, "invalid #{label}: #{bound.inspect} for :#{col.type} column (#{err})"
        end

        coerced
      end

      def validate_constraints(val, col, record)
        violations = []
        if col.allowed_values && !value_in_allowed?(val, col)
          labels = col.display_values || col.allowed_values.map { |v| stringify_value(v) }
          violations << [:inclusion, { allowed: labels.join(", ") }, nil]
        end
        if col.pattern && !col.pattern.match?(stringify_value(val))
          violations << [:pattern, { pattern: col.pattern.inspect }, nil]
        end
        if col.min
          min_bound = normalize_bound(col.min, val)
          violations << [:min, { min: stringify_value(col.min) }, nil] if val < min_bound
        end
        if col.max
          max_bound = normalize_bound(col.max, val)
          violations << [:max, { max: stringify_value(col.max) }, nil] if val > max_bound
        end
        if col.validator.respond_to?(:call)
          custom = invoke_validator(col.validator, val, record)
          if custom.is_a?(String) && !custom.empty?
            violations << [:custom, {}, custom]
          elsif custom == false
            violations << [:invalid, {}, nil]
          end
        end
        violations
      end

      def normalize_bound(bound, val)
        if val.is_a?(Date) && !val.is_a?(DateTime) && bound.respond_to?(:to_date) && !bound.is_a?(Date)
          bound.to_date
        elsif val.is_a?(Time) && bound.is_a?(Date) && !bound.is_a?(DateTime)
          Time.new(bound.year, bound.month, bound.day, 0, 0, 0, val.utc_offset)
        elsif val.is_a?(Time) && bound.is_a?(Date) && bound.respond_to?(:to_time)
          bound.to_time
        else
          bound
        end
      end

      def stringify_value(val)
        val.is_a?(BigDecimal) ? val.to_s("F") : val.to_s
      end

      def strip_whitespace(str)
        str.gsub(/\A[\s\u00A0\u3000\u200B\u200C\u2060\uFEFF]+|[\s\u00A0\u3000\u200B\u200C\u2060\uFEFF]+\z/, "")
      end

      def strip_invisible(str)
        str.gsub(INVISIBLE_CHAR_REGEX, "")
      end

      def to_hankaku(str)
        str.tr(
          "！-～　￥−‐–—―",
          "!-~ ¥\\-\\-\\-\\-\\-"
        )
      end

      def strip_currency_symbols(str)
        cleaned = str.sub(/\A([+-]?)[\s\u00A0\u3000]*[¥￥$＄€£][\s\u00A0\u3000]*/, '\1')
        cleaned = cleaned.sub(/[\s\u00A0\u3000]*[¥￥$＄€£円]\z/, "")
        strip_whitespace(cleaned)
      end
      private_class_method :strip_currency_symbols

      def clean_numeric_string(str, col)
        cleaned = strip_whitespace(strip_invisible(str))
        cleaned = strip_currency_symbols(cleaned) if col.strip_currency

        if (match = /\A(?:\((.*)\)|（(.*)）)\z/.match(cleaned))
          inner = strip_whitespace(match[1] || match[2])
          inner = strip_currency_symbols(inner) if col.strip_currency
          cleaned = "-#{inner}" unless inner.empty? || /\A[+\-▲△(（]/.match?(inner)
        elsif (match = /\A[▲△][\s\u00A0\u3000]*(.*)\z/.match(cleaned))
          rest = match[1]
          rest = strip_currency_symbols(rest) if col.strip_currency
          cleaned = "-#{rest}" unless rest.empty? || /\A[+\-▲△(（]/.match?(rest)
        end

        if col.strip_commas && cleaned.match?(/\A[+-]?\d{1,3}(?:,\d{3})+(?:\.\d+)?(?:[eE][+-]?\d+)?\z/)
          cleaned = cleaned.delete(",")
        end
        cleaned.sub(/\A([+-])[\s\u00A0\u3000]+/, '\1')
      end
      private_class_method :clean_numeric_string

      def coerce_integer(val, col)
        return [val, nil] if val.is_a?(Integer)
        return [val.to_i, nil] if val.is_a?(Float) && val.finite? && val.modulo(1).zero?

        cleaned = clean_numeric_string(val.to_s, col)
        return [nil, :invalid_integer] if cleaned.include?("_")

        [Integer(cleaned, 10), nil]
      rescue ArgumentError
        [nil, :invalid_integer]
      end
      private_class_method :coerce_integer

      def coerce_float(val, col)
        if val.is_a?(Numeric)
          num = val.to_f
          return num.finite? ? [num, nil] : [nil, :invalid_float]
        end

        cleaned = clean_numeric_string(val.to_s, col)
        return [nil, :invalid_float] if cleaned.include?("_") || /\A[+-]?0[xX]/.match?(cleaned)

        num = Float(cleaned)
        num.finite? ? [num, nil] : [nil, :invalid_float]
      rescue ArgumentError
        [nil, :invalid_float]
      end
      private_class_method :coerce_float

      def coerce_decimal(val, col)
        if val.is_a?(Numeric)
          return [nil, :invalid_decimal] if val.is_a?(Complex)
          return [nil, :invalid_decimal] if (val.is_a?(Float) || val.is_a?(BigDecimal)) && !val.finite?

          dec = if val.is_a?(BigDecimal)
                  val
                elsif val.is_a?(Rational)
                  BigDecimal(val, Float::DIG)
                else
                  BigDecimal(val.to_s)
                end
          return dec.finite? ? [dec, nil] : [nil, :invalid_decimal]
        end

        cleaned = clean_numeric_string(val.to_s, col)
        unless cleaned.match?(/\A[+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?\z/)
          return [nil, :invalid_decimal]
        end

        dec = BigDecimal(cleaned)
        dec.finite? ? [dec, nil] : [nil, :invalid_decimal]
      rescue ArgumentError
        [nil, :invalid_decimal]
      end
      private_class_method :coerce_decimal

      def coerce_date(val)
        return [val, nil] if val.is_a?(Date) && !val.is_a?(DateTime)
        return [val.to_date, nil] if !val.is_a?(String) && val.respond_to?(:to_date)
        return [nil, :invalid_date] if val.is_a?(Numeric)

        parts = parse_date_components(strip_whitespace(strip_invisible(val.to_s)))
        return [nil, :invalid_date] unless parts

        [Date.new(parts[:year], parts[:mon], parts[:mday]), nil]
      rescue Date::Error, ArgumentError
        [nil, :invalid_date]
      end
      private_class_method :coerce_date

      def coerce_datetime(val)
        return [val, nil] if val.is_a?(Time)
        return [Time.utc(val.year, val.month, val.day), nil] if val.is_a?(Date) && !val.is_a?(DateTime)
        return [val.to_time, nil] if !val.is_a?(String) && val.respond_to?(:to_time)
        return [nil, :invalid_datetime] if val.is_a?(Numeric)

        str = strip_whitespace(strip_invisible(val.to_s))
        parts = parse_date_components(str)
        return [nil, :invalid_datetime] unless parts

        if parts[:has_zone]
          [Time.parse(str), nil]
        else
          [Time.utc(parts[:year], parts[:mon], parts[:mday], parts[:hour], parts[:min], parts[:sec]), nil]
        end
      rescue ArgumentError
        [nil, :invalid_datetime]
      end
      private_class_method :coerce_datetime

      def parse_date_components(str)
        if (era_parts = parse_japanese_era_date(str))
          return era_parts
        end

        if (match = JAPANESE_DATE_REGEX.match(str))
          year = match[1].to_i
          mon = match[2].to_i
          mday = match[3].to_i
          hour = match[4].to_i
          min = match[5].to_i
          sec = match[6].to_i
          return nil unless Date.valid_date?(year, mon, mday) && hour < 24 && min < 60 && sec < 60

          return { year: year, mon: mon, mday: mday, hour: hour, min: min, sec: sec, has_zone: false }
        end

        return nil if /\A[+-]?\d+\z/.match?(str) && !/\A\d{8}\z/.match?(str)
        return nil unless anchored_date_or_datetime?(str)

        if /\s+(?:AM|PM)\z/i.match?(str)
          hour_match = str.match(/\s(\d{1,2}):\d{2}/)
          if hour_match
            meridiem_hour = hour_match[1].to_i
            return nil unless meridiem_hour >= 1 && meridiem_hour <= 12
          end
        end

        parsed = Date._parse(str)
        unless parsed[:year] && parsed[:mon] && parsed[:mday] &&
               Date.valid_date?(parsed[:year], parsed[:mon], parsed[:mday])
          return nil
        end

        hour = parsed[:hour] || 0
        min = parsed[:min] || 0
        sec_int = parsed[:sec] || 0
        return nil if hour >= 24 || min >= 60 || sec_int >= 60

        {
          year: parsed[:year],
          mon: parsed[:mon],
          mday: parsed[:mday],
          hour: hour,
          min: min,
          sec: sec_int + (parsed[:sec_fraction] || 0),
          has_zone: !parsed[:offset].nil? || !parsed[:zone].nil?
        }
      end
      private_class_method :parse_date_components

      def parse_japanese_era_date(str)
        normalized = to_hankaku(str)
        match = JAPANESE_ERA_KANJI_DATE_REGEX.match(normalized) ||
                JAPANESE_ERA_SHORT_DATE_REGEX.match(normalized)
        return nil unless match

        era = JAPANESE_ERAS[match[1].upcase]
        return nil unless era

        era_year = match[2] == "元" ? 1 : match[2].to_i
        return nil if era_year < 1

        year = era[:offset] + era_year
        mon = match[3].to_i
        mday = match[4].to_i
        hour = match[5].to_i
        min = match[6].to_i
        sec = match[7].to_i
        return nil unless Date.valid_date?(year, mon, mday) && hour < 24 && min < 60 && sec < 60

        date = Date.new(year, mon, mday)
        return nil if date < era[:min]
        return nil if era[:max] && date > era[:max]

        { year: year, mon: mon, mday: mday, hour: hour, min: min, sec: sec, has_zone: false }
      end
      private_class_method :parse_japanese_era_date

      def anchored_date_or_datetime?(str)
        /\A\d{4}[-\/.]\d{1,2}[-\/.]\d{1,2}(?:[T\s]\d{1,2}:\d{2}(?::\d{2}(?:\.\d+)?)?(?:\s*(?:Z|[+-](?:[01]\d|2[0-3]):?[0-5]\d|UTC|GMT))?)?\z/i.match?(str) ||
          /\A\d{8}\z/.match?(str) ||
          /\A\d{1,2}[-\/]\d{1,2}[-\/]\d{4}(?:\s+\d{1,2}:\d{2}(?::\d{2}(?:\.\d+)?)?(?:\s*(?:AM|PM|Z|[+-](?:[01]\d|2[0-3]):?[0-5]\d|UTC|GMT))?)?\z/i.match?(str) ||
          /\A(?:\d{1,2}\s+[A-Za-z]{3,9}\s+\d{4}|[A-Za-z]{3,9}\s+\d{1,2},?\s+\d{4})(?:\s+\d{1,2}:\d{2}(?::\d{2}(?:\.\d+)?)?(?:\s*(?:AM|PM|Z|[+-](?:[01]\d|2[0-3]):?[0-5]\d|UTC|GMT))?)?\z/i.match?(str) ||
          /\A(?:Mon|Tue|Wed|Thu|Fri|Sat|Sun),?\s+\d{1,2}\s+[A-Za-z]{3,9}\s+\d{4}(?:\s+\d{1,2}:\d{2}(?::\d{2})?(?:\s*(?:Z|[+-](?:[01]\d|2[0-3])[0-5]\d|UTC|GMT))?)?\z/i.match?(str)
      end
      private_class_method :anchored_date_or_datetime?

      def coerce_boolean(val)
        return [val, nil] if val == true || val == false

        token = strip_whitespace(strip_invisible(val.to_s)).downcase
        return [true, nil] if TRUE_STRINGS.include?(token)
        return [false, nil] if FALSE_STRINGS.include?(token)

        [nil, :invalid_boolean]
      end
      private_class_method :coerce_boolean

      def value_in_allowed?(val, col)
        col.allowed_values.any? { |allowed| allowed == val }
      end
      private_class_method :value_in_allowed?

      def invoke_validator(validator, val, record)
        fn = Callable.to_callable(validator)
        return fn.call(val) if Callable.c_varargs_callable?(fn)

        pos_count, has_rest = Callable.positional_signature(fn.parameters)
        if !has_rest && pos_count == 1
          fn.call(val)
        else
          fn.call(val, record)
        end
      end
      private_class_method :invoke_validator
    end
    private_constant :Coercer
  end
end
