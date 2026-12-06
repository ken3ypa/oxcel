# frozen_string_literal: true

module Oxcel
  # Explicit Excel formula wrapper: Oxcel.formula("=SUM(A2:A100)")
  class Formula
    attr_reader :expression

    def initialize(expression)
      @expression = expression.to_s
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
      @url = url.to_s
      @text = text&.to_s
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

    def ==(other)
      other.is_a?(Cell) && @value == other.value && @style == other.style
    end
    alias eql? ==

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
      @id = id
      @workbook = workbook
    end

    def ==(other)
      other.is_a?(Style) && @id == other.id && @workbook.equal?(other.workbook)
    end
    alias eql? ==

    def hash
      [Style, @id, @workbook&.object_id].hash
    end

    def inspect
      "#<#{self.class.name} id=#{@id}>"
    end
  end

  # Represents an Excel formula/cell error value (e.g. "#DIV/0!", "#N/A", "#REF!")
  # returned when reading spreadsheets so error cells are distinct from plain strings.
  class CellError
    attr_reader :code

    def initialize(code)
      @code = code.to_s
    end

    def to_s
      @code
    end

    def ==(other)
      other.is_a?(CellError) && @code == other.code
    end
    alias eql? ==

    def hash
      [CellError, @code].hash
    end

    def inspect
      "#<#{self.class.name} #{@code.inspect}>"
    end
  end
end
