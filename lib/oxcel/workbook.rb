# frozen_string_literal: true

module Oxcel
  # High-level workbook writer powered by Rust's rust_xlsxwriter.
  class Workbook
    def initialize(
      constant_memory: nil,
      default_date_format: nil,
      default_datetime_format: nil,
      escape_formulas: nil,
      large_integers: nil,
      on_truncate: nil,
      strict: false
    )
      cfg = Oxcel.config
      date_fmt = default_date_format.nil? ? cfg.default_date_format.to_s : default_date_format.to_s
      datetime_fmt = default_datetime_format.nil? ? cfg.default_datetime_format.to_s : default_datetime_format.to_s
      raise ArgumentError, "default_date_format cannot be empty" if date_fmt.strip.empty?
      raise ArgumentError, "default_datetime_format cannot be empty" if datetime_fmt.strip.empty?

      policy = WritePolicy.resolve(
        escape_formulas: escape_formulas,
        large_integers: large_integers,
        on_truncate: on_truncate,
        strict: strict,
        config: cfg
      )

      @native = NativeWriter.new(
        date_fmt,
        datetime_fmt,
        policy.escape_formulas,
        policy.large_integers.to_s,
        policy.on_truncate.to_s
      )
      @native.set_workbook_id(object_id)
      @constant_memory = constant_memory.nil? ? !!cfg.constant_memory : !!constant_memory
      @styles = {}
      @sheet_names = []
    end

    def initialize_copy(_other)
      raise TypeError, "Oxcel::Workbook cannot be duplicated"
    end

    def closed?
      @native.closed?
    end

    def add_style(**options)
      raise ClosedWorkbookError, "workbook already saved" if closed?

      normalized = {}
      options.each do |k, v|
        next if v.nil?

        key = k.to_s
        if %w[bold italic strikethrough text_wrap shrink].include?(key)
          next unless v

          val = true
        elsif key == "font_size" && v.is_a?(Numeric) && !v.is_a?(Complex)
          val = v.to_f
        elsif %w[font_color bg_color border_color].include?(key) && (v.is_a?(String) || v.is_a?(Symbol))
          val = canonicalize_hex_color(v.to_s)
        elsif v.is_a?(Symbol)
          val = v.to_s.dup.freeze
        elsif v.is_a?(String)
          val = v.dup.freeze
        else
          val = v
        end
        normalized[key] = val
      end
      normalized.freeze
      @styles[normalized] ||= Style.new(@native.add_format(normalized), self)
    end

    def with_escape_formulas(enabled, &block)
      return block.call if enabled.nil?

      previous = @native.set_escape_formulas(!!enabled)
      begin
        block.call
      ensure
        @native.set_escape_formulas(previous)
      end
    end

    def with_write_policies(escape_formulas: nil, large_integers: nil, on_truncate: nil, &block)
      norm_large_int = large_integers.nil? ? nil : Configuration.normalize_large_integers(large_integers).to_s
      norm_truncate = on_truncate.nil? ? nil : Configuration.normalize_on_truncate(on_truncate).to_s

      prev_escape = escape_formulas.nil? ? nil : @native.set_escape_formulas(!!escape_formulas)
      prev_large_int = nil
      prev_truncate = nil
      begin
        prev_large_int = @native.set_large_integers(norm_large_int) unless norm_large_int.nil?
        prev_truncate = @native.set_on_truncate(norm_truncate) unless norm_truncate.nil?
        block.call
      ensure
        @native.set_on_truncate(prev_truncate) unless prev_truncate.nil?
        @native.set_large_integers(prev_large_int) unless prev_large_int.nil?
        @native.set_escape_formulas(prev_escape) unless prev_escape.nil?
      end
    end

    def add_sheet(name = nil, constant_memory: @constant_memory, hidden: false, &block)
      sheet_name = name.nil? ? next_default_sheet_name : name.to_s.dup.freeze
      idx = @native.add_sheet(sheet_name, !!constant_memory)
      @native.set_sheet_hidden(idx, true) if hidden
      @sheet_names << sheet_name
      sheet = Sheet.new(@native, idx, sheet_name, self)
      block.call(sheet) if block
      sheet
    end

    def save(path)
      @native.save(Input.coerce_path(path))
    end

    def to_bytes
      @native.to_bytes
    end

    def inspect
      state = closed? ? " (closed)" : ""
      "#<#{self.class.name} sheets=#{@sheet_names.inspect} constant_memory=#{@constant_memory}#{state}>"
    end

    private

    def canonicalize_hex_color(raw)
      clean = raw.delete_prefix("#")
      if clean.match?(/\A[0-9a-fA-F]{3}\z/)
        "##{clean.each_char.map { |c| c * 2 }.join.upcase}".freeze
      elsif clean.match?(/\A[0-9a-fA-F]{6}\z/)
        "##{clean.upcase}".freeze
      else
        raw.dup.freeze
      end
    end

    def next_default_sheet_name
      used = @sheet_names.each_with_object({}) { |n, acc| acc[n.downcase] = true }
      num = @sheet_names.size + 1
      num += 1 while used["sheet#{num}"]
      "Sheet#{num}"
    end
  end
end
