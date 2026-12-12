# frozen_string_literal: true

module Oxcel
  # Declarative Excel exporter DSL with Rails integration
  # and batched constant-memory Rust streaming.
  #
  #   class OrderExporter
  #     include Oxcel::Exporter
  #
  #     sheet_name "Orders"
  #     constant_memory true
  #     freeze_header true
  #     autofilter true
  #     header_style bold: true, bg_color: "#1F4E78", font_color: "#FFFFFF", align: :center
  #     page_setup orientation: :landscape, paper_size: :a4, fit_to_pages: [1, 0], repeat_rows: [0, 0]
  #
  #     column :id,         header: "ID",     width: 10
  #     column :customer,   header: "Customer", width: 24 do |order|
  #       order.customer_name
  #     end
  #     column :amount,     header: "Amount", width: 14, num_format: "#,##0", align: :right
  #     column :ordered_on, header: "Date",   width: 14, num_format: "yyyy/mm/dd"
  #     column :internal,   header: "Internal", if: ->(params) { params[:admin] }
  #
  #     after_write do |sheet|
  #       sheet.add_row(["Total", nil, Oxcel.formula("=SUM(C2:C#{sheet.row_count})")])
  #     end
  #   end
  module Exporter
    MAX_SHEET_NAME_LENGTH = 31
    MAX_ROW_HEIGHT = 409.0

    Column = Struct.new(:name, :header, :width, :style_options, :condition, :extractor, keyword_init: true)

    class Config
      attr_accessor :columns, :sheet_name, :constant_memory, :escape_formulas, :fast_pluck,
                    :freeze_header, :autofilter, :include_header, :header_style, :header_height,
                    :page_setup, :tab_color, :after_write_hooks,
                    :large_integers, :on_truncate, :strict

      def initialize
        @columns = []
        @sheet_name = nil
        @constant_memory = true
        @escape_formulas = nil
        @fast_pluck = false
        @freeze_header = false
        @autofilter = false
        @include_header = true
        @header_style = nil
        @header_height = nil
        @page_setup = nil
        @tab_color = nil
        @after_write_hooks = []
        @large_integers = nil
        @on_truncate = nil
        @strict = false
      end

      def deep_copy
        copy = dup
        copy.columns = @columns.map do |col|
          duplicated = col.dup
          duplicated.style_options = duplicated.style_options&.dup
          duplicated
        end
        copy.header_style = deep_dup_obj(@header_style)
        copy.page_setup = deep_dup_obj(@page_setup)
        copy.after_write_hooks = @after_write_hooks.dup
        copy
      end

      private

      def deep_dup_obj(obj)
        case obj
        when Hash
          obj.transform_values { |v| deep_dup_obj(v) }
        when Array
          obj.map { |v| deep_dup_obj(v) }
        else
          obj
        end
      end
    end

    STYLE_KEYS = %i[
      bold italic strikethrough underline font_size font_name font_color bg_color
      num_format align valign border border_top border_bottom border_left
      border_right border_color text_wrap shrink indent rotation
    ].freeze

    def self.included(base)
      base.extend(ClassMethods)
      base.instance_variable_set(:@_oxcel_exporter_config, Config.new)
    end

    module ClassMethods
      def included(base)
        super
        base.extend(ClassMethods)
        base.instance_variable_set(:@_oxcel_exporter_config, _oxcel_exporter_config.deep_copy)
      end

      def inherited(subclass)
        super
        subclass.instance_variable_set(:@_oxcel_exporter_config, _oxcel_exporter_config.deep_copy)
      end

      def _oxcel_exporter_config
        @_oxcel_exporter_config ||= Config.new
      end

      def _oxcel_exporter_columns
        _oxcel_exporter_config.columns
      end

      def sheet_name(name = nil)
        return _oxcel_exporter_config.sheet_name || default_sheet_name if name.nil?

        _oxcel_exporter_config.sheet_name = name.to_s
      end

      def constant_memory(enabled = nil)
        return _oxcel_exporter_config.constant_memory if enabled.nil?

        _oxcel_exporter_config.constant_memory = !!enabled
      end

      def escape_formulas(enabled = nil)
        return _oxcel_exporter_config.escape_formulas if enabled.nil?

        _oxcel_exporter_config.escape_formulas = !!enabled
      end

      def large_integers(policy = nil)
        return _oxcel_exporter_config.large_integers if policy.nil?

        _oxcel_exporter_config.large_integers = Configuration.normalize_large_integers(policy)
      end

      def on_truncate(policy = nil)
        return _oxcel_exporter_config.on_truncate if policy.nil?

        _oxcel_exporter_config.on_truncate = Configuration.normalize_on_truncate(policy)
      end

      def strict(enabled = nil)
        return _oxcel_exporter_config.strict if enabled.nil?

        _oxcel_exporter_config.strict = !!enabled
      end

      def fast_pluck(enabled = nil)
        return _oxcel_exporter_config.fast_pluck if enabled.nil?

        _oxcel_exporter_config.fast_pluck = !!enabled
      end

      def freeze_header(enabled = nil)
        return _oxcel_exporter_config.freeze_header if enabled.nil?

        _oxcel_exporter_config.freeze_header = !!enabled
      end

      def autofilter(enabled = nil)
        return _oxcel_exporter_config.autofilter if enabled.nil?

        _oxcel_exporter_config.autofilter = !!enabled
      end

      def include_header(enabled = nil)
        return _oxcel_exporter_config.include_header if enabled.nil?

        _oxcel_exporter_config.include_header = !!enabled
      end

      def header_style(**options)
        return _oxcel_exporter_config.header_style if options.empty?

        unknown = options.keys - STYLE_KEYS
        unless unknown.empty?
          raise ArgumentError, "unknown header_style option(s): #{unknown.join(', ')}"
        end

        _oxcel_exporter_config.header_style = options
      end

      def header_height(height = nil)
        return _oxcel_exporter_config.header_height if height.nil?

        val = if height.is_a?(Numeric) && !height.is_a?(Complex)
                height.to_f
              elsif height.is_a?(String)
                Float(height)
              else
                raise ArgumentError, "header_height must be a finite number in (0, 409], got #{height.inspect}"
              end
        if !val.finite? || val <= 0.0 || val > MAX_ROW_HEIGHT
          raise ArgumentError, "header_height must be a finite number in (0, 409], got #{height.inspect}"
        end

        _oxcel_exporter_config.header_height = val
      rescue ArgumentError
        raise ArgumentError, "header_height must be a finite number in (0, 409], got #{height.inspect}"
      end

      def page_setup(**options)
        return _oxcel_exporter_config.page_setup if options.empty?

        _oxcel_exporter_config.page_setup = options
      end

      def tab_color(hex = nil)
        return _oxcel_exporter_config.tab_color if hex.nil?

        _oxcel_exporter_config.tab_color = hex.to_s
      end

      def column(name, header: nil, width: nil, style: nil, if: nil, **inline_style, &block)
        raise ArgumentError, "column name cannot be nil" if name.nil?
        unless style.nil? || style.is_a?(Hash)
          raise ArgumentError, "style must be a Hash or nil"
        end

        condition = binding.local_variable_get(:if)
        base_style = style ? style.transform_keys(&:to_sym) : {}
        merged_style = base_style.merge(inline_style)
        unknown = merged_style.keys - STYLE_KEYS
        unless unknown.empty?
          raise ArgumentError, "unknown column option(s): #{unknown.join(', ')}"
        end

        sym_name = name.to_sym
        col_def = Column.new(
          name: sym_name,
          header: (header || name.to_s).to_s,
          width: width,
          style_options: merged_style.empty? ? nil : merged_style,
          condition: condition,
          extractor: block
        )
        cols = _oxcel_exporter_config.columns
        existing_idx = cols.index { |col| col.name == sym_name }
        if existing_idx
          cols[existing_idx] = col_def
        else
          cols << col_def
        end
        col_def
      end

      def columns(*names, **shared_options, &block)
        names.each { |col_name| column(col_name, **shared_options, &block) }
      end

      def after_write(&block)
        raise ArgumentError, "block is required for after_write" unless block_given?

        _oxcel_exporter_config.after_write_hooks << block
      end

      private

      def default_sheet_name
        raw = name ? name.split("::").last : "Sheet1"
        raw.slice(0, MAX_SHEET_NAME_LENGTH)
      end
    end

    attr_reader :records, :params

    def initialize(
      records,
      params: {},
      sheet_name: nil,
      constant_memory: nil,
      escape_formulas: nil,
      fast_pluck: nil,
      large_integers: nil,
      on_truncate: nil,
      strict: nil
    )
      @records = records
      @params = params
      @sheet_name_override = sheet_name
      @constant_memory_override = constant_memory
      @escape_formulas_override = escape_formulas
      @fast_pluck_override = fast_pluck
      @large_integers_override = large_integers
      @on_truncate_override = on_truncate
      @strict_override = strict
    end

    def write_to(workbook)
      exporter_class = self.class
      config = exporter_class._oxcel_exporter_config
      columns = active_columns(config.columns)
      constant_memory = @constant_memory_override.nil? ? config.constant_memory : !!@constant_memory_override
      policy = WritePolicy.resolve_overrides(
        escape_formulas: resolved_escape_formulas,
        large_integers: resolved_large_integers,
        on_truncate: resolved_on_truncate,
        strict: resolved_strict
      )
      sheet_name = (@sheet_name_override || exporter_class.sheet_name).to_s

      column_styles = columns.map do |col|
        col.style_options ? workbook.add_style(**col.style_options) : nil
      end
      header_style = config.header_style ? workbook.add_style(**config.header_style) : nil
      extractors = columns.map { |col| compile_extractor(col) }
      column_count = columns.size

      workbook.with_write_policies(
        escape_formulas: policy.escape_formulas,
        large_integers: policy.large_integers,
        on_truncate: policy.on_truncate
      ) do
        workbook.add_sheet(sheet_name, constant_memory: constant_memory) do |sheet|
          sheet.tab_color(config.tab_color) if config.tab_color
          sheet.page_setup(**config.page_setup) if config.page_setup

          if column_count > 0
            widths = columns.map(&:width)
            sheet.column_widths(*widths) if widths.any?

            if config.include_header
              sheet.row_height(0, config.header_height) if config.header_height
              sheet.add_row(columns.map(&:header), style: header_style)
              sheet.freeze_panes(1, 0) if config.freeze_header
            end

            use_fast_pluck = @fast_pluck_override.nil? ? config.fast_pluck : !!@fast_pluck_override
            if use_fast_pluck && fast_pluck_eligible?(columns)
              stream_via_pluck(sheet, columns, column_styles)
            else
              stream_via_extractors(sheet, extractors, column_count, column_styles)
            end
          end

          data_last_row = sheet.row_count - 1

          config.after_write_hooks.each do |hook|
            invoke_hook(hook, sheet, workbook)
          end

          if config.autofilter && config.include_header && column_count > 0 && data_last_row >= 0
            sheet.autofilter(0, 0, data_last_row, column_count - 1)
          end
        end
      end
    end

    def save(path)
      Oxcel.write(
        path,
        constant_memory: resolved_constant_memory,
        escape_formulas: resolved_escape_formulas,
        large_integers: resolved_large_integers,
        on_truncate: resolved_on_truncate,
        strict: resolved_strict
      ) do |workbook|
        write_to(workbook)
      end
    end
    alias to_file save

    def to_bytes
      Oxcel.to_bytes(
        constant_memory: resolved_constant_memory,
        escape_formulas: resolved_escape_formulas,
        large_integers: resolved_large_integers,
        on_truncate: resolved_on_truncate,
        strict: resolved_strict
      ) do |workbook|
        write_to(workbook)
      end
    end

    def inspect
      sheet_name = (@sheet_name_override || self.class.sheet_name).to_s
      "#<#{self.class.name} sheet=#{sheet_name.inspect} columns=#{self.class._oxcel_exporter_columns.size}>"
    end

    private

    def resolved_constant_memory
      @constant_memory_override.nil? ? self.class.constant_memory : !!@constant_memory_override
    end

    def resolved_escape_formulas
      @escape_formulas_override.nil? ? self.class.escape_formulas : !!@escape_formulas_override
    end

    def resolved_large_integers
      val = @large_integers_override.nil? ? self.class.large_integers : @large_integers_override
      val.nil? ? nil : Configuration.normalize_large_integers(val)
    end

    def resolved_on_truncate
      val = @on_truncate_override.nil? ? self.class.on_truncate : @on_truncate_override
      val.nil? ? nil : Configuration.normalize_on_truncate(val)
    end

    def resolved_strict
      @strict_override.nil? ? !!self.class.strict : !!@strict_override
    end

    def stream_via_extractors(sheet, extractors, column_count, column_styles)
      source_enum = batch_stream_enumerable(@records)
      sheet.stream(source_enum, styles: column_styles) do |record|
        row = Array.new(column_count)
        idx = 0
        while idx < column_count
          row[idx] = extractors[idx].call(record)
          idx += 1
        end
        row
      end
    end

    def relation_has_custom_order_or_bounds?(relation)
      (relation.respond_to?(:order_values) && !Array(relation.order_values).empty?) ||
        (relation.respond_to?(:limit_value) && !relation.limit_value.nil?) ||
        (relation.respond_to?(:offset_value) && !relation.offset_value.nil?) ||
        (relation.respond_to?(:group_values) && !Array(relation.group_values).empty?)
    end

    def model_has_no_primary_key?(records)
      model_class = records.respond_to?(:model) ? records.model : records
      model_class.respond_to?(:primary_key) && model_class.primary_key.nil?
    end

    def batch_stream_enumerable(records)
      if records.respond_to?(:find_each) && !relation_has_custom_order_or_bounds?(records) && !model_has_no_primary_key?(records)
        Enumerator.new do |yielder|
          records.find_each(batch_size: Sheet::BATCH_SIZE) { |rec| yielder << rec }
        end
      else
        records
      end
    end

    def fast_pluck_eligible?(columns)
      return false if columns.empty?
      return false if columns.any? { |col| !col.extractor.nil? }
      return false unless @records.respond_to?(:in_batches) && @records.respond_to?(:pluck)
      return false if relation_has_custom_order_or_bounds?(@records)
      return false if model_has_no_primary_key?(@records)
      return false if @records.respond_to?(:distinct_value) && @records.distinct_value
      return false if @records.respond_to?(:joins_values) && !Array(@records.joins_values).empty?
      return false if @records.respond_to?(:left_outer_joins_values) && !Array(@records.left_outer_joins_values).empty?
      return false if @records.respond_to?(:eager_load_values) && !Array(@records.eager_load_values).empty?
      return false if @records.respond_to?(:includes_values) && !Array(@records.includes_values).empty?
      return false if @records.respond_to?(:references_values) && !Array(@records.references_values).empty?

      model_class = @records.respond_to?(:model) ? @records.model : @records
      if model_class.respond_to?(:column_names)
        db_cols = model_class.column_names.map(&:to_s)
        return false unless columns.all? { |col| db_cols.include?(col.name.to_s) }
      end

      true
    end

    def stream_via_pluck(sheet, columns, column_styles)
      col_names = columns.map(&:name)
      @records.in_batches(of: Sheet::BATCH_SIZE) do |batch|
        plucked = batch.pluck(*col_names)
        rows = col_names.size == 1 ? plucked.map { |val| [val] } : plucked
        sheet.add_rows(rows, styles: column_styles) unless rows.empty?
      end
    end

    def invoke_hook(hook, sheet, workbook)
      fn = Callable.to_callable(hook)
      if Callable.c_varargs_callable?(fn)
        fn.call(sheet)
        return
      end

      params_spec = fn.parameters
      kwargs = Callable.filter_kwargs(params_spec, @params)
      pos_count, has_rest = Callable.positional_signature(params_spec)
      pos_args = if has_rest || pos_count >= 3
                   [sheet, workbook, @params]
                 elsif pos_count == 2
                   [sheet, @params]
                 elsif pos_count == 1
                   [sheet]
                 else
                   []
                 end
      kwargs ? fn.call(*pos_args, **kwargs) : fn.call(*pos_args)
    end

    def active_columns(columns)
      columns.select do |col|
        cond = col.condition
        if cond.nil?
          true
        elsif !cond.respond_to?(:call)
          !!cond
        else
          evaluate_condition(cond)
        end
      end
    end

    def evaluate_condition(cond)
      fn = Callable.to_callable(cond)
      return !!fn.call(@params) if Callable.c_varargs_callable?(fn)

      params_spec = fn.parameters
      kwargs = Callable.filter_kwargs(params_spec, @params)
      pos_count, has_rest = Callable.positional_signature(params_spec)
      has_pos = pos_count > 0 || has_rest
      if kwargs && !has_pos
        !!fn.call(**kwargs)
      elsif fn.arity == 0
        !!fn.call
      elsif kwargs
        !!fn.call(@params, **kwargs)
      else
        !!fn.call(@params)
      end
    end

    def compile_extractor(col)
      if col.extractor
        block = Callable.to_callable(col.extractor)
        return block if Callable.c_varargs_callable?(block)

        block_params = block.parameters
        kwargs = Callable.filter_kwargs(block_params, @params)
        pos_count, has_rest = Callable.positional_signature(block_params)
        params = @params

        if kwargs
          if pos_count == 0 && !has_rest
            ->(_rec) { block.call(**kwargs) }
          elsif pos_count >= 2 || has_rest
            ->(rec) { block.call(rec, params, **kwargs) }
          else
            ->(rec) { block.call(rec, **kwargs) }
          end
        elsif pos_count == 0 && !has_rest
          ->(_rec) { block.call }
        elsif pos_count >= 2 || has_rest
          ->(rec) { block.call(rec, params) }
        else
          block
        end
      else
        sym = col.name
        str = sym.to_s
        ->(rec) do
          if rec.is_a?(Hash)
            rec.key?(sym) ? rec[sym] : rec[str]
          else
            rec.public_send(sym)
          end
        end
      end
    end
  end
end
