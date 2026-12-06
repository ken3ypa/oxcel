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
end
