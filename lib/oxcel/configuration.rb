# frozen_string_literal: true

module Oxcel
  # Global configuration:
  #
  #   Oxcel.configure do |config|
  #     config.coerce_integers = true
  #     config.constant_memory = true
  #     config.escape_formulas = true
  #     config.default_date_format = "yyyy/mm/dd"
  #     config.default_datetime_format = "yyyy/mm/dd hh:mm:ss"
  #   end
  class Configuration
    LARGE_INTEGER_POLICIES = %i[float string raise].freeze
    TRUNCATE_POLICIES = %i[truncate warn raise].freeze
    DUPLICATE_HEADER_POLICIES = %i[last raise].freeze
    DEFAULT_MAX_UNCOMPRESSED_SIZE = 256 * 1024 * 1024

    def self.normalize_max_uncompressed_size(val)
      unless val.is_a?(Integer) && val > 0
        raise ArgumentError, "max_uncompressed_size must be a positive Integer, got #{val.inspect}"
      end

      val
    end

    def self.normalize_large_integers(val)
      sym = val.is_a?(Symbol) || val.is_a?(String) ? val.to_sym : nil
      unless LARGE_INTEGER_POLICIES.include?(sym)
        raise ArgumentError, "invalid large_integers policy: #{val.inspect} (expected :float, :string, or :raise)"
      end

      sym
    end

    def self.normalize_on_truncate(val)
      sym = val.is_a?(Symbol) || val.is_a?(String) ? val.to_sym : nil
      unless TRUNCATE_POLICIES.include?(sym)
        raise ArgumentError, "invalid on_truncate policy: #{val.inspect} (expected :truncate, :warn, or :raise)"
      end

      sym
    end

    def self.normalize_duplicate_headers(val)
      sym = val.is_a?(Symbol) || val.is_a?(String) ? val.to_sym : nil
      unless DUPLICATE_HEADER_POLICIES.include?(sym)
        raise ArgumentError, "invalid duplicate_headers policy: #{val.inspect} (expected :last or :raise)"
      end

      sym
    end

    def self.normalize_locale(val)
      unless val.is_a?(Symbol) || val.is_a?(String)
        raise ArgumentError, "invalid locale: #{val.inspect} (expected Symbol or String)"
      end

      str = val.to_s.strip
      raise ArgumentError, "locale cannot be empty" if str.empty?

      str.downcase.tr("_", "-").to_sym
    end

    attr_accessor :coerce_integers, :constant_memory, :escape_formulas, :strict_sheet
    attr_reader :default_date_format, :default_datetime_format,
                :large_integers, :on_truncate, :duplicate_headers, :locale,
                :max_uncompressed_size

    def initialize
      @coerce_integers = false
      @constant_memory = false
      @escape_formulas = false
      @strict_sheet = false
      @large_integers = :float
      @on_truncate = :truncate
      @duplicate_headers = :last
      @locale = :en
      @max_uncompressed_size = DEFAULT_MAX_UNCOMPRESSED_SIZE
      @default_date_format = "yyyy-mm-dd"
      @default_datetime_format = "yyyy-mm-dd hh:mm:ss"
    end

    def large_integers=(val)
      @large_integers = self.class.normalize_large_integers(val)
    end

    def on_truncate=(val)
      @on_truncate = self.class.normalize_on_truncate(val)
    end

    def duplicate_headers=(val)
      @duplicate_headers = self.class.normalize_duplicate_headers(val)
    end

    def locale=(val)
      @locale = self.class.normalize_locale(val)
    end

    def max_uncompressed_size=(val)
      @max_uncompressed_size = self.class.normalize_max_uncompressed_size(val)
    end

    def default_date_format=(val)
      str = val.to_s
      raise ArgumentError, "default_date_format cannot be empty" if str.strip.empty?

      @default_date_format = str
    end

    def default_datetime_format=(val)
      str = val.to_s
      raise ArgumentError, "default_datetime_format cannot be empty" if str.strip.empty?

      @default_datetime_format = str
    end

    def inspect
      "#<#{self.class.name} coerce_integers=#{@coerce_integers.inspect} " \
        "constant_memory=#{@constant_memory.inspect} " \
        "escape_formulas=#{@escape_formulas.inspect} " \
        "large_integers=#{@large_integers.inspect} " \
        "on_truncate=#{@on_truncate.inspect} " \
        "duplicate_headers=#{@duplicate_headers.inspect} " \
        "strict_sheet=#{@strict_sheet.inspect} " \
        "locale=#{@locale.inspect} " \
        "max_uncompressed_size=#{@max_uncompressed_size.inspect} " \
        "default_date_format=#{@default_date_format.inspect} " \
        "default_datetime_format=#{@default_datetime_format.inspect}>"
    end
  end

  WritePolicy = Struct.new(:escape_formulas, :large_integers, :on_truncate, keyword_init: true) do
    def self.resolve(escape_formulas: nil, large_integers: nil, on_truncate: nil, strict: false, config: Oxcel.config)
      escape = escape_formulas.nil? ? !!config.escape_formulas : !!escape_formulas
      large_int = if large_integers.nil?
                    strict ? :raise : config.large_integers
                  else
                    Configuration.normalize_large_integers(large_integers)
                  end
      truncate_mode = if on_truncate.nil?
                        strict ? :raise : config.on_truncate
                      else
                        Configuration.normalize_on_truncate(on_truncate)
                      end
      new(escape_formulas: escape, large_integers: large_int, on_truncate: truncate_mode).freeze
    end

    def self.resolve_overrides(escape_formulas: nil, large_integers: nil, on_truncate: nil, strict: false)
      escape = escape_formulas.nil? ? nil : !!escape_formulas
      large_int = if large_integers.nil?
                    strict ? :raise : nil
                  else
                    Configuration.normalize_large_integers(large_integers)
                  end
      truncate_mode = if on_truncate.nil?
                        strict ? :raise : nil
                      else
                        Configuration.normalize_on_truncate(on_truncate)
                      end
      new(escape_formulas: escape, large_integers: large_int, on_truncate: truncate_mode).freeze
    end
  end
  private_constant :WritePolicy
end
