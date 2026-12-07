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

      JAPANESE_DATE_REGEX = /\A(\d{4})年(\d{1,2})月(\d{1,2})日(?:\s*[（(][月火水木金土日](?:曜(?:日)?)?[）)])?(?:[\s\u00A0\u3000]+(\d{1,2}):(\d{1,2})(?::(\d{1,2}))?)?\z/

      module_function

      def coerce_value(raw_val, col)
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
        messages = []
        if col.allowed_values && !value_in_allowed?(val, col)
          messages << "must be one of: #{col.allowed_values.join(', ')}"
        end
        if col.pattern && !col.pattern.match?(stringify_value(val))
          messages << "does not match expected pattern #{col.pattern.inspect}"
        end
        if col.min
          min_bound = normalize_bound(col.min, val)
          messages << "must be >= #{stringify_value(col.min)}" if val < min_bound
        end
        if col.max
          max_bound = normalize_bound(col.max, val)
          messages << "must be <= #{stringify_value(col.max)}" if val > max_bound
        end
        if col.validator.respond_to?(:call)
          custom = invoke_validator(col.validator, val, record)
          if custom.is_a?(String) && !custom.empty?
            messages << custom
          elsif custom == false
            messages << "is invalid"
          end
        end
        messages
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
        str.gsub(/\A[\s\u00A0\u3000]+|[\s\u00A0\u3000]+\z/, "")
      end

      def to_hankaku(str)
        str.tr(
          "！-～　￥−‐–—―",
          "!-~ ¥\\-\\-\\-\\-\\-"
        )
      end

      def clean_numeric_string(str, col)
        cleaned = strip_whitespace(str)
        if col.strip_currency
          cleaned = cleaned.sub(/\A([+-]?)[\s\u00A0\u3000]*[¥￥$＄€£][\s\u00A0\u3000]*/, '\1')
          cleaned = cleaned.sub(/[\s\u00A0\u3000]*[¥￥$＄€£]\z/, "")
          cleaned = strip_whitespace(cleaned)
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
        return [nil, "must be an integer"] if cleaned.include?("_")

        [Integer(cleaned, 10), nil]
      rescue ArgumentError
        [nil, "must be an integer"]
      end
      private_class_method :coerce_integer

      def coerce_float(val, col)
        if val.is_a?(Numeric)
          num = val.to_f
          return num.finite? ? [num, nil] : [nil, "must be a number"]
        end

        cleaned = clean_numeric_string(val.to_s, col)
        return [nil, "must be a number"] if cleaned.include?("_") || /\A[+-]?0[xX]/.match?(cleaned)

        num = Float(cleaned)
        num.finite? ? [num, nil] : [nil, "must be a number"]
      rescue ArgumentError
        [nil, "must be a number"]
      end
      private_class_method :coerce_float

      def coerce_decimal(val, col)
        if val.is_a?(Numeric)
          return [nil, "must be a decimal number"] if val.is_a?(Complex)
          return [nil, "must be a decimal number"] if (val.is_a?(Float) || val.is_a?(BigDecimal)) && !val.finite?

          dec = if val.is_a?(BigDecimal)
                  val
                elsif val.is_a?(Rational)
                  BigDecimal(val, Float::DIG)
                else
                  BigDecimal(val.to_s)
                end
          return dec.finite? ? [dec, nil] : [nil, "must be a decimal number"]
        end

        cleaned = clean_numeric_string(val.to_s, col)
        unless cleaned.match?(/\A[+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?\z/)
          return [nil, "must be a decimal number"]
        end

        dec = BigDecimal(cleaned)
        dec.finite? ? [dec, nil] : [nil, "must be a decimal number"]
      rescue ArgumentError
        [nil, "must be a decimal number"]
      end
      private_class_method :coerce_decimal

      def coerce_date(val)
        return [val, nil] if val.is_a?(Date) && !val.is_a?(DateTime)
        return [val.to_date, nil] if !val.is_a?(String) && val.respond_to?(:to_date)
        return [nil, "must be a valid date"] if val.is_a?(Numeric)

        parts = parse_date_components(strip_whitespace(val.to_s))
        return [nil, "must be a valid date"] unless parts

        [Date.new(parts[:year], parts[:mon], parts[:mday]), nil]
      rescue Date::Error, ArgumentError
        [nil, "must be a valid date"]
      end
      private_class_method :coerce_date

      def coerce_datetime(val)
        return [val, nil] if val.is_a?(Time)
        return [Time.utc(val.year, val.month, val.day), nil] if val.is_a?(Date) && !val.is_a?(DateTime)
        return [val.to_time, nil] if !val.is_a?(String) && val.respond_to?(:to_time)
        return [nil, "must be a valid datetime"] if val.is_a?(Numeric)

        str = strip_whitespace(val.to_s)
        parts = parse_date_components(str)
        return [nil, "must be a valid datetime"] unless parts

        if parts[:has_zone]
          [Time.parse(str), nil]
        else
          [Time.utc(parts[:year], parts[:mon], parts[:mday], parts[:hour], parts[:min], parts[:sec]), nil]
        end
      rescue ArgumentError
        [nil, "must be a valid datetime"]
      end
      private_class_method :coerce_datetime

      def parse_date_components(str)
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

        token = strip_whitespace(val.to_s).downcase
        return [true, nil] if TRUE_STRINGS.include?(token)
        return [false, nil] if FALSE_STRINGS.include?(token)

        [nil, "must be a boolean"]
      end
      private_class_method :coerce_boolean

      def value_in_allowed?(val, col)
        formatted = stringify_value(val)
        return true if col.allowed_values.include?(formatted)

        col.allowed_values.any? do |allowed|
          if val.is_a?(Numeric)
            begin
              BigDecimal(allowed) == val
            rescue ArgumentError
              false
            end
          elsif col.type == :date || col.type == :datetime
            coerced, err = coerce_value(allowed, col)
            !err && coerced == val
          else
            false
          end
        end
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
