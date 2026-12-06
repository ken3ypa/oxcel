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
    attr_accessor :coerce_integers, :constant_memory, :escape_formulas,
                  :default_date_format, :default_datetime_format

    def initialize
      @coerce_integers = false
      @constant_memory = false
      @escape_formulas = false
      @default_date_format = "yyyy-mm-dd"
      @default_datetime_format = "yyyy-mm-dd hh:mm:ss"
    end

    def inspect
      "#<#{self.class.name} coerce_integers=#{@coerce_integers.inspect} " \
        "constant_memory=#{@constant_memory.inspect} " \
        "escape_formulas=#{@escape_formulas.inspect} " \
        "default_date_format=#{@default_date_format.inspect} " \
        "default_datetime_format=#{@default_datetime_format.inspect}>"
    end
  end
end
