# frozen_string_literal: true

module Oxcel
  # Alba-inspired declarative Excel exporter DSL with zero-boilerplate Rails integration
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
  #     column :amount,     header: "金額",   width: 14, format: "#,##0", align: :right
  #     column :ordered_on, header: "注文日", width: 14, format: "yyyy/mm/dd"
  #     column :internal,   header: "内部",   if: ->(params) { params[:admin] }
  #   end
  #
  #   OrderExporter.new(Order.find_each, params: { admin: true }).to_file("orders.xlsx")
  #   bytes = OrderExporter.new(Order.find_each).to_bytes
  module Resource
    ColumnDef = Struct.new(:name, :header, :width, :style_options, :condition, :extractor, keyword_init: true)

    STYLE_KEYS = %i[
      bold italic strikethrough underline font_size font_name font_color bg_color
      num_format format align valign border border_top border_bottom border_left
      border_right border_color text_wrap shrink indent rotation
    ].freeze

    def self.included(base)
      base.extend(ClassMethods)
      base.instance_variable_set(:@_oxcel_columns, [])
      base.instance_variable_set(:@_oxcel_sheet_name, nil)
      base.instance_variable_set(:@_oxcel_constant_memory, true)
      base.instance_variable_set(:@_oxcel_freeze_header, false)
      base.instance_variable_set(:@_oxcel_autofilter, false)
      base.instance_variable_set(:@_oxcel_include_header, true)
      base.instance_variable_set(:@_oxcel_header_style, nil)
      base.instance_variable_set(:@_oxcel_header_height, nil)
      base.instance_variable_set(:@_oxcel_page_setup, nil)
      base.instance_variable_set(:@_oxcel_tab_color, nil)
    end

    module ClassMethods
      def inherited(subclass)
        super
        subclass.instance_variable_set(:@_oxcel_columns, @_oxcel_columns.dup)
        subclass.instance_variable_set(:@_oxcel_sheet_name, @_oxcel_sheet_name)
        subclass.instance_variable_set(:@_oxcel_constant_memory, @_oxcel_constant_memory)
        subclass.instance_variable_set(:@_oxcel_freeze_header, @_oxcel_freeze_header)
        subclass.instance_variable_set(:@_oxcel_autofilter, @_oxcel_autofilter)
        subclass.instance_variable_set(:@_oxcel_include_header, @_oxcel_include_header)
        subclass.instance_variable_set(:@_oxcel_header_style, @_oxcel_header_style&.dup)
        subclass.instance_variable_set(:@_oxcel_header_height, @_oxcel_header_height)
        subclass.instance_variable_set(:@_oxcel_page_setup, @_oxcel_page_setup&.dup)
        subclass.instance_variable_set(:@_oxcel_tab_color, @_oxcel_tab_color)
      end

      def _oxcel_columns
        @_oxcel_columns
      end

      def sheet_name(name = nil)
        return @_oxcel_sheet_name || default_sheet_name if name.nil?

        @_oxcel_sheet_name = name.to_s
      end

      def constant_memory(enabled = nil)
        return @_oxcel_constant_memory if enabled.nil?

        @_oxcel_constant_memory = !!enabled
      end

      def freeze_header(enabled = nil)
        return @_oxcel_freeze_header if enabled.nil?

        @_oxcel_freeze_header = !!enabled
      end

      def autofilter(enabled = nil)
        return @_oxcel_autofilter if enabled.nil?

        @_oxcel_autofilter = !!enabled
      end

      def include_header(enabled = nil)
        return @_oxcel_include_header if enabled.nil?

        @_oxcel_include_header = !!enabled
      end

      def header_style(**options)
        return @_oxcel_header_style if options.empty?

        @_oxcel_header_style = options
      end

      def header_height(height = nil)
        return @_oxcel_header_height if height.nil?

        @_oxcel_header_height = height.to_f
      end

      def page_setup(**options)
        return @_oxcel_page_setup if options.empty?

        @_oxcel_page_setup = options
      end

      def tab_color(hex = nil)
        return @_oxcel_tab_color if hex.nil?

        @_oxcel_tab_color = hex.to_s
      end

      # Declare an export column.
      # Any style option (`format:`, `align:`, `bold:`, `bg_color:`, etc.) can be passed directly
      # or nested inside `style: { ... }`.
      def column(name, header: nil, width: nil, style: nil, if: nil, **inline_style, &block)
        raise ArgumentError, "column name cannot be nil" if name.nil?

        condition = binding.local_variable_get(:if)
        unknown = inline_style.keys - STYLE_KEYS
        unless unknown.empty?
          raise ArgumentError, "unknown column option(s): #{unknown.join(', ')}"
        end

        merged_style = (style || {}).merge(inline_style)
        @_oxcel_columns << ColumnDef.new(
          name: name.to_sym,
          header: (header || name.to_s),
          width: width,
          style_options: merged_style.empty? ? nil : merged_style,
          condition: condition,
          extractor: block
        )
      end

      private

      def default_sheet_name
        raw = self.name ? self.name.split("::").last : "Sheet1"
        raw.slice(0, 31)
      end
    end

    attr_reader :records, :params

    def initialize(records, params: {}, sheet_name: nil, constant_memory: nil)
      @records = records
      @params = params
      @sheet_name_override = sheet_name
      @constant_memory_override = constant_memory
    end

    # Write this resource as a worksheet inside an existing Oxcel::Workbook (supports multi-sheet workbooks!)
    def write_to(workbook)
      klass = self.class
      cols = active_columns(klass._oxcel_columns)
      cm = @constant_memory_override.nil? ? klass.constant_memory : !!@constant_memory_override
      sname = (@sheet_name_override || klass.sheet_name).to_s

      col_styles = cols.map do |c|
        c.style_options ? workbook.add_style(**c.style_options) : nil
      end
      h_style = klass.header_style ? workbook.add_style(**klass.header_style) : nil

      # Pre-resolve extractors once before the hot loop (Alba-style zero-overhead dispatch)
      extractors = cols.map { |c| compile_extractor(c) }
      col_count = cols.size

      workbook.add_sheet(sname, constant_memory: cm) do |sheet|
        sheet.tab_color(klass.tab_color) if klass.tab_color
        sheet.page_setup(**klass.page_setup) if klass.page_setup

        widths = cols.map(&:width)
        sheet.column_widths(*widths) if widths.any?

        if klass.include_header
          sheet.row_height(0, klass.header_height) if klass.header_height
          sheet.add_row(cols.map(&:header), style: h_style)
          sheet.freeze_panes(1, 0) if klass.freeze_header
        end

        sheet.stream(@records, styles: col_styles) do |record|
          row = Array.new(col_count)
          i = 0
          while i < col_count
            row[i] = extractors[i].call(record)
            i += 1
          end
          row
        end

        if klass.autofilter && klass.include_header && col_count > 0 && sheet.row_count > 0
          sheet.autofilter(0, 0, sheet.row_count - 1, col_count - 1)
        end
      end
    end

    def to_file(path)
      cm = @constant_memory_override.nil? ? self.class.constant_memory : !!@constant_memory_override
      Oxcel.write(path, constant_memory: cm) { |wb| write_to(wb) }
    end

    def to_bytes
      cm = @constant_memory_override.nil? ? self.class.constant_memory : !!@constant_memory_override
      Oxcel.to_bytes(constant_memory: cm) { |wb| write_to(wb) }
    end

    private

    def active_columns(cols)
      cols.select do |col|
        cond = col.condition
        if cond.nil?
          true
        elsif cond.arity == 0
          !!cond.call
        else
          !!cond.call(@params)
        end
      end
    end

    def compile_extractor(col)
      if col.extractor
        block = col.extractor
        block_params = block.parameters
        if block_params.empty?
          ->(_rec) { block.call }
        elsif block_params.size >= 2 || block_params.any? { |type, _| type == :rest }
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
