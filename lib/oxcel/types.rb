# frozen_string_literal: true

module Oxcel
  # Explicit Excel formula wrapper: Oxcel.formula("=SUM(A2:A100)")
  class Formula
    attr_reader :expression

    def initialize(expression)
      expr = expression.to_s.dup.freeze
      raise ArgumentError, "formula expression cannot be empty" if expr.strip.empty?

      @expression = expr
    end

    def _oxcel_formula
      @expression
    end

    def to_s
      @expression
    end

    def ==(other)
      other.is_a?(Formula) && @expression == other.expression
    end
    alias eql? ==

    def hash
      [Formula, @expression].hash
    end

    def inspect
      "#<#{self.class.name} #{@expression.inspect}>"
    end
  end

  # Hyperlink wrapper: Oxcel.link("https://example.com", "Example")
  class Hyperlink
    attr_reader :url, :text

    def initialize(url, text = nil)
      raw_url = url.to_s.dup.freeze
      raise ArgumentError, "hyperlink url cannot be empty" if raw_url.strip.empty?

      @url = raw_url
      @text = text.nil? ? nil : text.to_s.dup.freeze
    end

    def to_s
      @text || @url
    end

    def _oxcel_url
      @url
    end

    def _oxcel_text
      @text
    end

    def ==(other)
      other.is_a?(Hyperlink) && @url == other.url && @text == other.text
    end
    alias eql? ==

    def hash
      [Hyperlink, @url, @text].hash
    end

    def inspect
      if @text
        "#<#{self.class.name} url=#{@url.inspect} text=#{@text.inspect}>"
      else
        "#<#{self.class.name} url=#{@url.inspect}>"
      end
    end
  end

  # Per-cell styled value wrapper: Oxcel.cell(1200, style: money_style)
  class Cell
    attr_reader :value, :style

    def initialize(value, style: nil)
      if !style.nil? && !style.is_a?(Style)
        raise ArgumentError, "cell style must be an Oxcel::Style or nil"
      end

      @value = value
      @style = style
    end

    def _oxcel_cell_value
      @value
    end

    def _oxcel_cell_style_id
      @style&.id
    end

    def _oxcel_cell_workbook_id
      @style&.workbook&.object_id
    end

    def to_s
      @value.to_s
    end

    def ==(other)
      other.is_a?(Cell) && @value == other.value && @style == other.style
    end

    def eql?(other)
      other.is_a?(Cell) && @value.eql?(other.value) && @style.eql?(other.style)
    end

    def hash
      [Cell, @value, @style].hash
    end

    def inspect
      if @style
        "#<#{self.class.name} value=#{@value.inspect} style=#{@style.inspect}>"
      else
        "#<#{self.class.name} value=#{@value.inspect}>"
      end
    end
  end

  # Reusable style handle backed by a cached Rust Format
  class Style
    attr_reader :id, :workbook

    def initialize(id, workbook = nil)
      raise ArgumentError, "style id must be an Integer >= 0" unless id.is_a?(Integer) && id >= 0

      @id = id
      @workbook = workbook
    end

    def ==(other)
      other.is_a?(Style) && @id == other.id && @workbook.equal?(other.workbook)
    end

    def eql?(other)
      other.is_a?(Style) && @id.eql?(other.id) && @workbook.equal?(other.workbook)
    end

    def hash
      [Style, @id, @workbook&.object_id].hash
    end

    def inspect
      "#<#{self.class.name} id=#{@id}>"
    end
  end

  # Represents an Excel formula/cell error value (e.g. "#DIV/0!", "#N/A", "#REF!")
  # returned when reading spreadsheets so error cells are distinct from plain strings.
  class ErrorValue
    attr_reader :code

    def initialize(code)
      @code = code.to_s.dup.freeze
    end

    def to_s
      @code
    end

    def ==(other)
      other.is_a?(ErrorValue) && @code == other.code
    end
    alias eql? ==

    def hash
      [ErrorValue, @code].hash
    end

    def inspect
      "#<#{self.class.name} #{@code.inspect}>"
    end
  end

  # Rich text value wrapper for multi-styled text within a single cell:
  #   Oxcel.rich_text([["Important: ", bold_red], ["Due Friday", nil]])
  class RichText
    attr_reader :segments

    def initialize(segments)
      unless segments.is_a?(Array) && !segments.empty?
        raise ArgumentError, "rich_text requires a non-empty Array of segments"
      end

      @segments = segments.map do |entry|
        if entry.is_a?(Array)
          text, style = entry
          if !style.nil? && !style.is_a?(Style)
            raise ArgumentError, "rich_text segment style must be an Oxcel::Style or nil"
          end
          [text.to_s.dup.freeze, style].freeze
        else
          [entry.to_s.dup.freeze, nil].freeze
        end
      end.freeze
    end

    def _oxcel_rich_segments
      @segments.map { |text, style| [text, style&.id, style&.workbook&.object_id] }
    end

    def to_s
      @segments.map(&:first).join
    end

    def ==(other)
      other.is_a?(RichText) && @segments == other.segments
    end
    alias eql? ==

    def hash
      [RichText, @segments].hash
    end

    def inspect
      "#<#{self.class.name} #{to_s.inspect} segments=#{@segments.size}>"
    end
  end

  class TimeOfDay
    include Comparable

    attr_reader :hour, :min, :sec, :usec
    alias minute min
    alias second sec

    def initialize(hour, min = 0, sec = 0, usec = 0)
      unless hour.is_a?(Integer) && hour.between?(0, 23)
        raise ArgumentError, "hour must be an Integer in 0..23, got #{hour.inspect}"
      end
      unless min.is_a?(Integer) && min.between?(0, 59)
        raise ArgumentError, "min must be an Integer in 0..59, got #{min.inspect}"
      end
      unless sec.is_a?(Integer) && sec.between?(0, 59)
        raise ArgumentError, "sec must be an Integer in 0..59, got #{sec.inspect}"
      end
      unless usec.is_a?(Integer) && usec.between?(0, 999_999)
        raise ArgumentError, "usec must be an Integer in 0..999_999, got #{usec.inspect}"
      end

      @hour = hour
      @min = min
      @sec = sec
      @usec = usec
    end

    def total_seconds
      (@hour * 3600) + (@min * 60) + @sec + (@usec / 1_000_000.0)
    end
    alias to_f total_seconds

    def to_i
      (@hour * 3600) + (@min * 60) + @sec
    end

    def to_serial
      total_seconds / 86_400.0
    end
    alias _oxcel_time_serial to_serial

    def strftime(fmt)
      Time.utc(2000, 1, 1, @hour, @min, @sec, @usec).strftime(fmt)
    end

    def to_s
      base = format("%02d:%02d:%02d", @hour, @min, @sec)
      return base if @usec == 0

      frac = format("%06d", @usec).sub(/0+\z/, "")
      "#{base}.#{frac}"
    end

    def <=>(other)
      return nil unless other.is_a?(TimeOfDay)

      [@hour, @min, @sec, @usec] <=> [other.hour, other.min, other.sec, other.usec]
    end

    def ==(other)
      other.is_a?(TimeOfDay) &&
        @hour == other.hour &&
        @min == other.min &&
        @sec == other.sec &&
        @usec == other.usec
    end
    alias eql? ==

    def hash
      [TimeOfDay, @hour, @min, @sec, @usec].hash
    end

    def inspect
      "#<#{self.class.name} #{self}>"
    end
  end

  class Duration
    include Comparable

    attr_reader :total_usec

    def self.from_microseconds(total_usec)
      unless total_usec.is_a?(Integer)
        raise ArgumentError, "total_usec must be an Integer, got #{total_usec.inspect}"
      end

      obj = allocate
      obj.instance_variable_set(:@total_usec, total_usec)
      obj
    end

    def initialize(hours: 0, min: 0, sec: 0, usec: 0, seconds: nil)
      if !seconds.nil?
        unless seconds.is_a?(Numeric) && !seconds.is_a?(Complex) && seconds.to_f.finite?
          raise ArgumentError, "seconds must be a finite Numeric, got #{seconds.inspect}"
        end

        @total_usec = (seconds.to_f * 1_000_000.0).round
      else
        unless hours.is_a?(Integer) && min.is_a?(Integer) && sec.is_a?(Integer) && usec.is_a?(Integer)
          raise ArgumentError, "hours, min, sec, and usec must be Integers"
        end

        components = [hours, min, sec, usec]
        has_neg = components.any?(&:negative?)
        has_pos = components.any?(&:positive?)
        if has_neg && has_pos
          raise ArgumentError, "hours, min, sec, and usec cannot mix positive and negative signs"
        end

        sign = has_neg ? -1 : 1
        @total_usec = sign * (((hours.abs * 3600) + (min.abs * 60) + sec.abs) * 1_000_000 + usec.abs)
      end
    end

    def negative?
      @total_usec < 0
    end

    def hours
      @total_usec.abs / 3_600_000_000
    end

    def min
      (@total_usec.abs % 3_600_000_000) / 60_000_000
    end
    alias minutes min

    def sec
      (@total_usec.abs % 60_000_000) / 1_000_000
    end
    alias seconds sec

    def usec
      @total_usec.abs % 1_000_000
    end

    def total_seconds
      @total_usec / 1_000_000.0
    end
    alias to_f total_seconds

    def to_i
      @total_usec / 1_000_000
    end

    def to_serial
      total_seconds / 86_400.0
    end
    alias _oxcel_duration_serial to_serial

    def to_s
      sign = negative? ? "-" : ""
      base = format("%s%02d:%02d:%02d", sign, hours, min, sec)
      return base if usec == 0

      frac = format("%06d", usec).sub(/0+\z/, "")
      "#{base}.#{frac}"
    end

    def <=>(other)
      return nil unless other.is_a?(Duration)

      @total_usec <=> other.total_usec
    end

    def ==(other)
      other.is_a?(Duration) && @total_usec == other.total_usec
    end
    alias eql? ==

    def hash
      [Duration, @total_usec].hash
    end

    def inspect
      "#<#{self.class.name} #{self}>"
    end
  end
end
