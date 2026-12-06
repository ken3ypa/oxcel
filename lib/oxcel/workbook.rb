# frozen_string_literal: true

module Oxcel
  # High-level workbook writer powered by Rust's rust_xlsxwriter.
  class Workbook
    def initialize(constant_memory: nil, default_date_format: nil, default_datetime_format: nil, escape_formulas: nil)
      cfg = Oxcel.config
      date_fmt = (default_date_format || cfg.default_date_format)&.to_s
      datetime_fmt = (default_datetime_format || cfg.default_datetime_format)&.to_s
      escape = escape_formulas.nil? ? !!cfg.escape_formulas : !!escape_formulas

      @native = NativeWriter.new(date_fmt, datetime_fmt, escape)
      @native.set_workbook_id(object_id)
      @constant_memory = constant_memory.nil? ? cfg.constant_memory : !!constant_memory
      @escape_formulas = escape
      @styles = {}
      @sheet_names = []
    end

    def closed?
      @native.closed?
    end

    def add_style(**options)
      raise ClosedWorkbookError, "workbook already saved" if closed?

      normalized = options.each_with_object({}) do |(k, v), acc|
        next if v.nil?

        acc[k.to_s] = v.is_a?(Symbol) ? v.to_s : v
      end
      @styles[normalized] ||= Style.new(@native.add_format(normalized), self)
    end

    def add_sheet(name = nil, constant_memory: @constant_memory)
      sheet_name = name.nil? ? next_default_sheet_name : name.to_s
      idx = @native.add_sheet(sheet_name, !!constant_memory)
      @sheet_names << sheet_name
      sheet = Sheet.new(@native, idx, sheet_name, self)
      yield sheet if block_given?
      sheet
    end

    def save(path)
      @native.save(path.to_s)
    end

    def to_bytes
      @native.to_bytes
    end

    def inspect
      state = closed? ? " (closed)" : ""
      "#<#{self.class.name} sheets=#{@sheet_names.inspect} constant_memory=#{@constant_memory}#{state}>"
    end

    private

    def next_default_sheet_name
      used = @sheet_names.each_with_object({}) { |n, acc| acc[n.downcase] = true }
      num = @sheet_names.size + 1
      num += 1 while used["sheet#{num}"]
      "Sheet#{num}"
    end
  end
end
