# frozen_string_literal: true

module Oxcel
  # Declarative Excel exporter DSL with Rails integration
  # and batched constant-memory Rust streaming.
  #
  #   class OrderExporter
  #     include Oxcel::Resource
  #
  #     sheet_name "売上データ"
  #     constant_memory true
  #     freeze_header true
  #     autofilter true
  #     header_style bold: true, bg_color: "#1F4E78", font_color: "#FFFFFF", align: :center
  #     page_setup orientation: :landscape, paper_size: :a4, fit_to_pages: [1, 0], repeat_rows: [0, 0]
  #
  #     column :id,         header: "ID",     width: 10
  #     column :customer,   header: "顧客名", width: 24 do |order|
  #       order.customer_name
  #     end
  #     column :amount,     header: "金額",   width: 14, num_format: "#,##0", align: :right
  #     column :ordered_on, header: "注文日", width: 14, num_format: "yyyy/mm/dd"
  #     column :internal,   header: "内部",   if: ->(params) { params[:admin] }
  #
  #     after_write do |sheet|
  #       sheet.add_row(["合計", nil, Oxcel.formula("=SUM(C2:C#{sheet.row_count})")])
  #     end
  #   end
  #
  #   OrderExporter.new(Order.find_each, params: { admin: true }).save("orders.xlsx")
  #   bytes = OrderExporter.new(Order.find_each).to_bytes
  module Resource
    ColumnDef = Struct.new(:name, :header, :width, :style_options, :condition, :extractor, keyword_init: true)

    # Encapsulates all class-level Resource settings so subclass inheritance never drifts.
    class Config
      attr_accessor :columns, :sheet_name, :constant_memory, :escape_formulas, :fast_pluck,
                    :freeze_header, :autofilter, :include_header, :header_style, :header_height,
                    :page_setup, :tab_color, :after_write_hooks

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
      end

      def deep_copy
        copy = dup
        copy.columns = @columns.map do |col|
          c = col.dup
          c.style_options = c.style_options&.dup
          c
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
      num_format format align valign border border_top border_bottom border_left
      border_right border_color text_wrap shrink indent rotation
    ].freeze

    def self.included(base)
      base.extend(ClassMethods)
      base.instance_variable_set(:@_oxcel_config, Config.new)
    end

    module ClassMethods
      def included(base)
        super
        base.extend(ClassMethods)
        base.instance_variable_set(:@_oxcel_config, _oxcel_config.deep_copy)
      end

      def inherited(subclass)
        super
        subclass.instance_variable_set(:@_oxcel_config, _oxcel_config.deep_copy)
      end

      def _oxcel_config
        @_oxcel_config ||= Config.new
      end

      def _oxcel_columns
        _oxcel_config.columns
      end

      def sheet_name(name = nil)
        return _oxcel_config.sheet_name || default_sheet_name if name.nil?

        _oxcel_config.sheet_name = name.to_s
      end

      def constant_memory(enabled = nil)
        return _oxcel_config.constant_memory if enabled.nil?

        _oxcel_config.constant_memory = !!enabled
      end

      def escape_formulas(enabled = nil)
        return _oxcel_config.escape_formulas if enabled.nil?

        _oxcel_config.escape_formulas = !!enabled
      end

      def fast_pluck(enabled = nil)
        return _oxcel_config.fast_pluck if enabled.nil?

        _oxcel_config.fast_pluck = !!enabled
      end

      def freeze_header(enabled = nil)
        return _oxcel_config.freeze_header if enabled.nil?

        _oxcel_config.freeze_header = !!enabled
      end

      def autofilter(enabled = nil)
        return _oxcel_config.autofilter if enabled.nil?

        _oxcel_config.autofilter = !!enabled
      end

      def include_header(enabled = nil)
        return _oxcel_config.include_header if enabled.nil?

        _oxcel_config.include_header = !!enabled
      end

      def header_style(**options)
        return _oxcel_config.header_style if options.empty?

        unknown = options.keys - STYLE_KEYS
        unless unknown.empty?
          raise ArgumentError, "unknown header_style option(s): #{unknown.join(', ')}"
        end

        _oxcel_config.header_style = options
      end

      def header_height(height = nil)
        return _oxcel_config.header_height if height.nil?

        val = if height.is_a?(Numeric) && !height.is_a?(Complex)
                height.to_f
              elsif height.is_a?(String)
                Float(height)
              else
                raise ArgumentError, "header_height must be a finite number in (0, 409], got #{height.inspect}"
              end
        if !val.finite? || val <= 0.0 || val > 409.0
          raise ArgumentError, "header_height must be a finite number in (0, 409], got #{height.inspect}"
        end

        _oxcel_config.header_height = val
      rescue ArgumentError
        raise ArgumentError, "header_height must be a finite number in (0, 409], got #{height.inspect}"
      end

      def page_setup(**options)
        return _oxcel_config.page_setup if options.empty?

        _oxcel_config.page_setup = options
      end

      def tab_color(hex = nil)
        return _oxcel_config.tab_color if hex.nil?

        _oxcel_config.tab_color = hex.to_s
      end

      # Declare an export column.
      # Any style option (`num_format:`, `format:`, `align:`, `bold:`, `bg_color:`, etc.)
      # can be passed directly or nested inside `style: { ... }`.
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
        col_def = ColumnDef.new(
          name: sym_name,
          header: (header || name.to_s).to_s,
          width: width,
          style_options: merged_style.empty? ? nil : merged_style,
          condition: condition,
          extractor: block
        )
        cols = _oxcel_config.columns
        existing_idx = cols.index { |c| c.name == sym_name }
        if existing_idx
          cols[existing_idx] = col_def
        else
          cols << col_def
        end
        col_def
      end

      def columns(*names, **shared_options, &block)
        names.each { |n| column(n, **shared_options, &block) }
      end

      # Register a hook executed after all data rows have been streamed (e.g. for totals/notes).
      # Receives `(sheet)` or `(sheet, params)` or `(sheet, workbook, params)`.
      def after_write(&block)
        raise ArgumentError, "block is required for after_write" unless block_given?

        _oxcel_config.after_write_hooks << block
      end

      private

      def default_sheet_name
        raw = self.name ? self.name.split("::").last : "Sheet1"
        raw.slice(0, 31)
      end
    end

    attr_reader :records, :params

    def initialize(records, params: {}, sheet_name: nil, constant_memory: nil, escape_formulas: nil, fast_pluck: nil)
      @records = records
      @params = params
      @sheet_name_override = sheet_name
      @constant_memory_override = constant_memory
      @escape_formulas_override = escape_formulas
      @fast_pluck_override = fast_pluck
    end

    # Write this resource as a worksheet inside an existing Oxcel::Workbook (supports multi-sheet workbooks!)
    def write_to(workbook)
      klass = self.class
      cfg = klass._oxcel_config
      cols = active_columns(cfg.columns)
      cm = @constant_memory_override.nil? ? cfg.constant_memory : !!@constant_memory_override
      escape = @escape_formulas_override.nil? ? cfg.escape_formulas : !!@escape_formulas_override
      sname = (@sheet_name_override || klass.sheet_name).to_s

      col_styles = cols.map do |c|
        c.style_options ? workbook.add_style(**c.style_options) : nil
      end
      h_style = cfg.header_style ? workbook.add_style(**cfg.header_style) : nil

      extractors = cols.map { |c| compile_extractor(c) }
      col_count = cols.size

      native = workbook.instance_variable_get(:@native)
      prev_escape = nil
      toggled_escape = false
      if !escape.nil? && native.respond_to?(:set_escape_formulas)
        prev_escape = native.set_escape_formulas(!!escape)
        toggled_escape = true
      end

      begin
        workbook.add_sheet(sname, constant_memory: cm) do |sheet|
          sheet.tab_color(cfg.tab_color) if cfg.tab_color
          sheet.page_setup(**cfg.page_setup) if cfg.page_setup

          if col_count > 0
            widths = cols.map(&:width)
            sheet.column_widths(*widths) if widths.any?

            if cfg.include_header
              sheet.row_height(0, cfg.header_height) if cfg.header_height
              sheet.add_row(cols.map(&:header), style: h_style)
              sheet.freeze_panes(1, 0) if cfg.freeze_header
            end

            use_fast_pluck = @fast_pluck_override.nil? ? cfg.fast_pluck : !!@fast_pluck_override
            if use_fast_pluck && fast_pluck_eligible?(cols)
              stream_via_pluck(sheet, cols, col_styles)
            else
              source_enum = batch_stream_enumerable(@records)
              sheet.stream(source_enum, styles: col_styles) do |record|
                row = Array.new(col_count)
                i = 0
                while i < col_count
                  row[i] = extractors[i].call(record)
                  i += 1
                end
                row
              end
            end
          end

          data_last_row = sheet.row_count - 1

          cfg.after_write_hooks.each do |hook|
            invoke_hook(hook, sheet, workbook)
          end

          if cfg.autofilter && cfg.include_header && col_count > 0 && data_last_row >= 0
            sheet.autofilter(0, 0, data_last_row, col_count - 1)
          end
        end
      ensure
        native.set_escape_formulas(prev_escape) if toggled_escape
      end
    end

    def save(path)
      cm = @constant_memory_override.nil? ? self.class.constant_memory : !!@constant_memory_override
      escape = @escape_formulas_override.nil? ? self.class.escape_formulas : !!@escape_formulas_override
      Oxcel.write(path, constant_memory: cm, escape_formulas: escape) { |workbook| write_to(workbook) }
    end
    alias to_file save

    def to_bytes
      cm = @constant_memory_override.nil? ? self.class.constant_memory : !!@constant_memory_override
      escape = @escape_formulas_override.nil? ? self.class.escape_formulas : !!@escape_formulas_override
      Oxcel.to_bytes(constant_memory: cm, escape_formulas: escape) { |workbook| write_to(workbook) }
    end

    def inspect
      sname = (@sheet_name_override || self.class.sheet_name).to_s
      "#<#{self.class.name} sheet=#{sname.inspect} columns=#{self.class._oxcel_columns.size}>"
    end

    private

    def relation_has_custom_order_or_bounds?(rel)
      (rel.respond_to?(:order_values) && !Array(rel.order_values).empty?) ||
        (rel.respond_to?(:limit_value) && !rel.limit_value.nil?) ||
        (rel.respond_to?(:offset_value) && !rel.offset_value.nil?) ||
        (rel.respond_to?(:group_values) && !Array(rel.group_values).empty?)
    end

    def batch_stream_enumerable(records)
      if records.respond_to?(:find_each) && !relation_has_custom_order_or_bounds?(records)
        Enumerator.new do |yielder|
          records.find_each(batch_size: Sheet::BATCH_SIZE) { |rec| yielder << rec }
        end
      else
        records
      end
    end

    def fast_pluck_eligible?(cols)
      return false if cols.empty?
      return false if cols.any? { |col| !col.extractor.nil? }
      return false unless @records.respond_to?(:in_batches) && @records.respond_to?(:pluck)
      return false if relation_has_custom_order_or_bounds?(@records)
      return false if @records.respond_to?(:distinct_value) && @records.distinct_value
      return false if @records.respond_to?(:joins_values) && !Array(@records.joins_values).empty?
      return false if @records.respond_to?(:left_outer_joins_values) && !Array(@records.left_outer_joins_values).empty?
      return false if @records.respond_to?(:eager_load_values) && !Array(@records.eager_load_values).empty?

      model_cls = @records.respond_to?(:model) ? @records.model : @records
      if model_cls.respond_to?(:column_names)
        db_cols = model_cls.column_names.map(&:to_s)
        return false unless cols.all? { |c| db_cols.include?(c.name.to_s) }
      end

      true
    end

    def stream_via_pluck(sheet, cols, col_styles)
      col_names = cols.map(&:name)
      @records.in_batches(of: Sheet::BATCH_SIZE) do |batch|
        plucked = batch.pluck(*col_names)
        rows = col_names.size == 1 ? plucked.map { |val| [val] } : plucked
        sheet.add_rows(rows, styles: col_styles) unless rows.empty?
      end
    end

    def callable_fn(obj)
      obj.is_a?(Proc) || obj.is_a?(Method) ? obj : obj.method(:call)
    end

    def filter_kwargs_for(params_spec, raw_params)
      return nil unless params_spec.any? { |t, _| %i[key keyreq keyrest].include?(t) }

      sym_params = (raw_params || {}).each_with_object({}) do |(k, v), acc|
        acc[k.to_sym] = v if k.is_a?(Symbol) || k.is_a?(String)
      end
      return sym_params if params_spec.any? { |t, _| t == :keyrest }

      allowed = params_spec.select { |t, _| t == :key || t == :keyreq }.map(&:last)
      sym_params.select { |k, _| allowed.include?(k) }
    end

    def invoke_hook(hook, sheet, workbook)
      fn = callable_fn(hook)
      if fn.arity == -1 && fn.source_location.nil?
        fn.call(sheet)
        return
      end

      params_spec = fn.parameters
      kwargs = filter_kwargs_for(params_spec, @params)
      pos_count = params_spec.count { |type, _| type == :req || type == :opt }
      has_rest = params_spec.any? { |type, _| type == :rest }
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

    def active_columns(cols)
      cols.select do |col|
        cond = col.condition
        if cond.nil?
          true
        elsif !cond.respond_to?(:call)
          !!cond
        else
          fn = callable_fn(cond)
          params_spec = fn.parameters
          kwargs = filter_kwargs_for(params_spec, @params)
          has_pos = params_spec.any? { |t, _| %i[req opt rest].include?(t) }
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
      end
    end

    def compile_extractor(col)
      if col.extractor
        block = callable_fn(col.extractor)
        return block if block.arity == -1 && block.source_location.nil?

        block_params = block.parameters
        kwargs = filter_kwargs_for(block_params, @params)
        pos_params = block_params.select { |type, _| %i[req opt rest].include?(type) }
        if kwargs
          params = @params
          if pos_params.empty?
            ->(_rec) { block.call(**kwargs) }
          elsif pos_params.size >= 2 || block_params.any? { |type, _| type == :rest }
            ->(rec) { block.call(rec, params, **kwargs) }
          else
            ->(rec) { block.call(rec, **kwargs) }
          end
        elsif pos_params.empty?
          ->(_rec) { block.call }
        elsif pos_params.size >= 2 || block_params.any? { |type, _| type == :rest }
          params = @params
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
