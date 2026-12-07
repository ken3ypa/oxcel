# frozen_string_literal: true

require_relative "schema/result"
require_relative "schema/coercer"
require_relative "schema/header_matcher"
require_relative "schema/template_builder"
require_relative "schema/importer"

module Oxcel
  # Bidirectional Excel schema DSL:
  # - Generates ready-to-fill `.xlsx` templates (headers, dropdowns, notes, widths, formats)
  # - Streams and validates uploaded spreadsheets with type coercion and A1 cell error reporting
  module Schema
    MAX_SHEET_NAME_LENGTH = 31
    MAX_ALLOWED_VALUES = 10_000
    private_constant :MAX_ALLOWED_VALUES
    SUPPORTED_TYPES = Coercer::SUPPORTED_TYPES
    AUTO_HEADER_SCAN_LIMIT = HeaderMatcher::AUTO_HEADER_SCAN_LIMIT
    TRUE_STRINGS = Coercer::TRUE_STRINGS
    FALSE_STRINGS = Coercer::FALSE_STRINGS

    Column = Struct.new(
      :name,
      :header,
      :aliases,
      :type,
      :required,
      :allowed_values,
      :pattern,
      :min,
      :max,
      :strip,
      :strip_commas,
      :strip_currency,
      :normalize_zenkaku,
      :default,
      :width,
      :num_format,
      :note,
      :validator,
      keyword_init: true
    )

    class Config
      attr_accessor :columns, :sheet_name, :header_row, :expand_merged,
                    :escape_formulas, :freeze_header, :autofilter

      def initialize
        @columns = []
        @sheet_name = nil
        @header_row = :auto
        @expand_merged = true
        @escape_formulas = true
        @freeze_header = true
        @autofilter = true
      end

      def deep_copy
        copy = dup
        copy.columns = @columns.map do |col|
          duplicated = col.dup
          duplicated.aliases = duplicated.aliases&.dup
          duplicated.allowed_values = duplicated.allowed_values&.dup
          duplicated
        end
        copy
      end
    end

    def self.included(base)
      base.extend(ClassMethods)
      base.instance_variable_set(:@_oxcel_schema_config, Config.new)
    end

    module ClassMethods
      def included(base)
        super
        base.extend(ClassMethods)
        base.instance_variable_set(:@_oxcel_schema_config, _oxcel_schema_config.deep_copy)
      end

      def inherited(subclass)
        super
        subclass.instance_variable_set(:@_oxcel_schema_config, _oxcel_schema_config.deep_copy)
      end

      def _oxcel_schema_config
        @_oxcel_schema_config ||= Config.new
      end

      def _oxcel_schema_columns
        _oxcel_schema_config.columns
      end

      def sheet_name(name = nil)
        return _oxcel_schema_config.sheet_name || default_sheet_name if name.nil?

        _oxcel_schema_config.sheet_name = name.to_s
      end

      def header_row(row = nil)
        return _oxcel_schema_config.header_row if row.nil?

        unless row == :auto || (row.is_a?(Integer) && row >= 1 && row <= A1::MAX_ROWS)
          raise ArgumentError, "header_row must be :auto or an Integer between 1 and #{A1::MAX_ROWS}"
        end

        _oxcel_schema_config.header_row = row
      end

      def expand_merged(enabled = nil)
        return _oxcel_schema_config.expand_merged if enabled.nil?

        _oxcel_schema_config.expand_merged = !!enabled
      end

      def escape_formulas(enabled = nil)
        return _oxcel_schema_config.escape_formulas if enabled.nil?

        _oxcel_schema_config.escape_formulas = !!enabled
      end

      def freeze_header(enabled = nil)
        return _oxcel_schema_config.freeze_header if enabled.nil?

        _oxcel_schema_config.freeze_header = !!enabled
      end

      def autofilter(enabled = nil)
        return _oxcel_schema_config.autofilter if enabled.nil?

        _oxcel_schema_config.autofilter = !!enabled
      end

      def column(
        name,
        header: nil,
        aliases: [],
        type: :string,
        required: false,
        in: nil,
        pattern: nil,
        min: nil,
        max: nil,
        strip: true,
        strip_commas: false,
        strip_currency: false,
        normalize_zenkaku: false,
        default: nil,
        width: nil,
        num_format: nil,
        note: nil,
        validate: nil
      )
        raise ArgumentError, "column name cannot be nil" if name.nil?

        col_type = type.to_sym
        unless SUPPORTED_TYPES.include?(col_type)
          raise ArgumentError, "unsupported column type: #{type.inspect} (expected #{SUPPORTED_TYPES.join(', ')})"
        end

        allowed = binding.local_variable_get(:in)
        allowed_values = normalize_allowed_values(allowed)
        if (min || max) && col_type == :boolean
          raise ArgumentError, "min/max constraints are not supported for :boolean columns"
        end

        sym_name = name.to_sym
        spec = Column.new(
          name: sym_name,
          header: (header || name.to_s).to_s,
          aliases: Array(aliases).map(&:to_s),
          type: col_type,
          required: !!required,
          allowed_values: allowed_values,
          pattern: pattern,
          min: min,
          max: max,
          strip: !!strip,
          strip_commas: !!strip_commas,
          strip_currency: !!strip_currency,
          normalize_zenkaku: !!normalize_zenkaku,
          default: default,
          width: width,
          num_format: num_format,
          note: note&.to_s,
          validator: validate
        )
        spec.min = Coercer.coerce_bound_option(min, spec, :min) unless min.nil?
        spec.max = Coercer.coerce_bound_option(max, spec, :max) unless max.nil?
        if !spec.min.nil? && !spec.max.nil?
          cmp_max = Coercer.normalize_bound(spec.max, spec.min)
          if spec.min > cmp_max
            raise ArgumentError, "min (#{Coercer.stringify_value(spec.min)}) cannot be greater than max (#{Coercer.stringify_value(spec.max)})"
          end
        end

        cols = _oxcel_schema_config.columns
        existing_idx = cols.index { |col| col.name == sym_name }
        if existing_idx
          cols[existing_idx] = spec
        else
          cols << spec
        end
        spec
      end

      def write_template(path, sample_rows: [], dropdown_rows: 500)
        Oxcel.write(path, constant_memory: false, escape_formulas: _oxcel_schema_config.escape_formulas) do |workbook|
          TemplateBuilder.build(
            workbook,
            config: _oxcel_schema_config,
            sheet_name: sheet_name,
            sample_rows: sample_rows,
            dropdown_rows: dropdown_rows
          )
        end
        path
      end

      def template_bytes(sample_rows: [], dropdown_rows: 500)
        Oxcel.to_bytes(constant_memory: false, escape_formulas: _oxcel_schema_config.escape_formulas) do |workbook|
          TemplateBuilder.build(
            workbook,
            config: _oxcel_schema_config,
            sheet_name: sheet_name,
            sample_rows: sample_rows,
            dropdown_rows: dropdown_rows
          )
        end
      end

      def import(path_or_io, sheet: nil, format: nil, password: nil, max_errors: 100)
        Importer.new(_oxcel_schema_config).import(
          path_or_io,
          sheet: sheet,
          format: format,
          password: password,
          max_errors: max_errors
        )
      end

      def each_valid_row(path_or_io, sheet: nil, format: nil, password: nil, on_error: nil, &block)
        unless block_given?
          return enum_for(:each_valid_row, path_or_io, sheet: sheet, format: format, password: password, on_error: on_error)
        end

        Importer.new(_oxcel_schema_config).each_valid_row(
          path_or_io,
          sheet: sheet,
          format: format,
          password: password,
          on_error: on_error,
          &block
        )
      end

      private

      def normalize_allowed_values(allowed)
        return nil if allowed.nil?

        unless allowed.is_a?(Enumerable)
          raise ArgumentError, "in: constraint must be an Enumerable, got #{allowed.class}"
        end

        if allowed.is_a?(Range)
          if allowed.begin.nil? || allowed.end.nil?
            raise ArgumentError, "in: constraint does not support endless or beginless Range; use min:/max: instead"
          end
          if allowed.begin.is_a?(Float) || allowed.end.is_a?(Float) ||
             allowed.begin.is_a?(BigDecimal) || allowed.end.is_a?(BigDecimal) ||
             allowed.begin.is_a?(Rational) || allowed.end.is_a?(Rational)
            raise ArgumentError, "in: constraint does not support continuous Range; use min:/max: instead"
          end

          size = allowed.size
          if size.is_a?(Numeric) && size > MAX_ALLOWED_VALUES
            raise ArgumentError, "in: constraint exceeds maximum of #{MAX_ALLOWED_VALUES} allowed values; use min:/max: instead"
          end
        end

        values = []
        allowed.each do |val|
          if values.size >= MAX_ALLOWED_VALUES
            raise ArgumentError, "in: constraint exceeds maximum of #{MAX_ALLOWED_VALUES} allowed values; use min:/max: instead"
          end
          values << Coercer.stringify_value(val)
        end
        values
      end

      def default_sheet_name
        raw = name ? name.split("::").last : "Sheet1"
        raw.slice(0, MAX_SHEET_NAME_LENGTH)
      end
    end
  end
end
