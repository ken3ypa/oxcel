# frozen_string_literal: true

require "stringio"
require_relative "../oxcel"

module Oxcel
  module Compat
    # Drop-in migration adapter for the `caxlsx` (`Axlsx::Package`) gem backed by Oxcel's
    # constant-memory Rust writer (`rust_xlsxwriter`).
    #
    #   require "oxcel/compat/caxlsx"
    #
    #   package = Oxcel::Compat::Caxlsx::Package.new
    #   package.use_shared_strings = true
    #   package.workbook.add_worksheet(name: "Sheet1") do |sheet|
    #     sheet.add_row(["ID", "Name"], types: %i[string string])
    #     sheet.add_row(["1", "Alice"], types: %i[string string])
    #   end
    #   package.serialize("out.xlsx")
    #   bytes = package.to_stream.read
    module Caxlsx
      # Utility for parsing A1 cell references ("A1", "B2:D5") and normalizing ARGB colors.
      module A1Ref
        module_function

        def parse_cell(ref)
          Oxcel::A1.parse_cell(ref)
        end

        def parse_range(range_str)
          Oxcel::A1.parse_range(range_str)
        end

        def normalize_color(hex)
          return nil if hex.nil?

          raw = hex.to_s.strip.delete_prefix("#")
          return nil if raw.empty?

          raw = raw[2, 6] if raw.length == 8 && raw.match?(/\A[0-9a-fA-F]{8}\z/)
          "##{raw}"
        end
      end

      # Translates caxlsx `wb.styles.add_style(...)` options into `Oxcel::Style`.
      class Styles
        BUILTIN_NUM_FMTS = {
          0 => "General",
          1 => "0",
          2 => "0.00",
          3 => "#,##0",
          4 => "#,##0.00",
          9 => "0%",
          10 => "0.00%",
          11 => "0.00E+00",
          12 => "# ?/?",
          13 => "# ??/??",
          14 => "yyyy-mm-dd",
          15 => "d-mmm-yy",
          16 => "d-mmm",
          17 => "mmm-yy",
          18 => "h:mm AM/PM",
          19 => "h:mm:ss AM/PM",
          20 => "h:mm",
          21 => "h:mm:ss",
          22 => "m/d/yy h:mm",
          37 => "#,##0 ;(#,##0)",
          38 => "#,##0 ;[Red](#,##0)",
          39 => "#,##0.00;(#,##0.00)",
          40 => "#,##0.00;[Red](#,##0.00)",
          45 => "mm:ss",
          46 => "[h]:mm:ss",
          47 => "mmss.0",
          48 => "##0.0E+0",
          49 => "@"
        }.freeze

        def initialize(oxcel_workbook)
          @oxcel_workbook = oxcel_workbook
        end

        def add_style(**options)
          @oxcel_workbook.add_style(**translate_style(options))
        end

        private

        def translate_style(opts)
          out = {}
          opts.each do |k, v|
            case k
            when :b, :bold
              out[:bold] = !!v
            when :i, :italic
              out[:italic] = !!v
            when :u, :underline
              out[:underline] = v == true ? :single : v
            when :strike, :strikethrough
              out[:strikethrough] = !!v
            when :sz, :font_size
              out[:font_size] = v
            when :font_name
              out[:font_name] = v
            when :fg_color, :font_color
              out[:font_color] = A1Ref.normalize_color(v)
            when :bg_color
              out[:bg_color] = A1Ref.normalize_color(v)
            when :format_code, :num_format, :format
              out[:num_format] = v
            when :num_fmt
              next if v.nil?

              if v.is_a?(Integer) && BUILTIN_NUM_FMTS.key?(v)
                out[:num_format] = BUILTIN_NUM_FMTS[v]
              else
                warn "[oxcel/compat/caxlsx] unsupported built-in num_fmt: #{v.inspect} (ignored)"
              end
            when :alignment
              translate_alignment(v, out) if v.is_a?(Hash)
            when :border
              translate_border(v, out)
            when :align, :valign, :text_wrap, :shrink, :indent, :rotation,
                 :border_top, :border_bottom, :border_left, :border_right, :border_color
              out[k] = v
            else
              warn "[oxcel/compat/caxlsx] unsupported style option: #{k.inspect} (ignored)"
            end
          end
          out
        end

        def translate_alignment(align_hash, out)
          out[:align] = align_hash[:horizontal] if align_hash.key?(:horizontal)
          out[:valign] = align_hash[:vertical] if align_hash.key?(:vertical)
          out[:text_wrap] = !!align_hash[:wrap_text] if align_hash.key?(:wrap_text)
          out[:indent] = align_hash[:indent] if align_hash.key?(:indent)
          out[:rotation] = align_hash[:text_rotation] if align_hash.key?(:text_rotation)
          out[:shrink] = !!align_hash[:shrink_to_fit] if align_hash.key?(:shrink_to_fit)
        end

        def translate_border(border_opt, out)
          if border_opt.is_a?(Hash)
            style = border_opt[:style] || :thin
            edges = border_opt[:edges]
            if edges.is_a?(Array) && !edges.empty?
              edges.each do |edge|
                case edge.to_sym
                when :top then out[:border_top] = style
                when :bottom then out[:border_bottom] = style
                when :left then out[:border_left] = style
                when :right then out[:border_right] = style
                end
              end
            else
              out[:border] = style
            end
            out[:border_color] = A1Ref.normalize_color(border_opt[:color]) if border_opt[:color]
          else
            out[:border] = border_opt
          end
        end
      end

      # Lightweight shim for `sheet.sheet_view.pane { |pane| pane.state = :frozen; pane.y_split = 1 }`
      class Pane
        attr_accessor :state, :x_split, :y_split

        def initialize
          @state = nil
          @x_split = 0
          @y_split = 0
        end
      end

      class SheetView
        def initialize(oxcel_sheet)
          @oxcel_sheet = oxcel_sheet
        end

        def pane
          p = Pane.new
          yield p if block_given?
          if p.state == :frozen || (p.y_split && p.y_split > 0) || (p.x_split && p.x_split > 0)
            @oxcel_sheet.freeze_panes(p.y_split.to_i, p.x_split.to_i)
          end
          p
        end
      end

      # caxlsx-compatible Worksheet wrapper over `Oxcel::Sheet`.
      class Worksheet
        attr_reader :name

        def initialize(oxcel_sheet, constant_memory: true)
          @oxcel_sheet = oxcel_sheet
          @name = oxcel_sheet.name
          @constant_memory = constant_memory
          @written_cells = constant_memory ? nil : {}
          @has_manual_widths = false
        end

        def row_count
          @oxcel_sheet.row_count
        end

        def add_row(values = [], style: nil, types: nil, height: nil)
          coerced = types.nil? ? values : coerce_values(values, types)
          row_idx = @oxcel_sheet.row_count
          @oxcel_sheet.row_height(row_idx, height) if height

          if @written_cells
            coerced.each_with_index do |val, col_idx|
              cell_style = style.is_a?(Array) ? style[col_idx] : style
              @written_cells[[row_idx, col_idx]] = [val, cell_style]
            end
          end

          if style.is_a?(Array)
            @oxcel_sheet.add_row(coerced, styles: style)
          else
            @oxcel_sheet.add_row(coerced, style: style)
          end

          self
        end

        def column_widths(*widths)
          @has_manual_widths = true if widths.any?
          @oxcel_sheet.column_widths(*widths)
          self
        end

        def merge_cells(range_str, text = nil, style: nil)
          r1, c1, r2, c2 = A1Ref.parse_range(range_str)
          if r1 == r2 && c1 == c2
            @oxcel_sheet.write_cell(r1, c1, text.to_s, style: style) unless text.nil?
            return self
          end
          if text.nil?
            cached = @written_cells&.dig([r1, c1])
            resolved_text = cached ? cached[0].to_s : ""
            resolved_style = style.nil? ? cached&.dig(1) : style
          else
            resolved_text = text.to_s
            resolved_style = style
          end
          @oxcel_sheet.merge_range(r1, c1, r2, c2, resolved_text, style: resolved_style)
          self
        end

        def auto_filter=(range_str)
          r1, c1, r2, c2 = A1Ref.parse_range(range_str)
          @oxcel_sheet.autofilter(r1, c1, r2, c2)
          range_str
        end

        def sheet_view
          @sheet_view ||= SheetView.new(@oxcel_sheet)
        end

        def add_comment(ref:, text:, author: nil, width: nil, height: nil)
          row_idx, col_idx = A1Ref.parse_cell(ref)
          @oxcel_sheet.add_note(
            row_idx,
            col_idx,
            text.to_s,
            author: author,
            width: width,
            height: height
          )
          self
        end

        def add_data_validation(range_str, opts = {})
          r1, c1, r2, c2 = A1Ref.parse_range(range_str)
          validation_type = opts[:type] || opts["type"]
          formula1 = opts[:formula1] || opts["formula1"]
          if validation_type.to_s == "list" && formula1
            values = parse_list_formula(formula1)
            @oxcel_sheet.add_dropdown(
              r1, c1, r2, c2, values,
              input_title: opts[:promptTitle] || opts[:prompt_title],
              input_message: opts[:prompt],
              error_message: opts[:error]
            )
          else
            warn "[oxcel/compat/caxlsx] unsupported data validation options: #{opts.inspect} (ignored)"
          end
          self
        end

        def _oxcel_apply_autowidth
          @oxcel_sheet.autofit(cjk: true) unless @has_manual_widths
        end

        private

        def coerce_values(values, types)
          values.each_with_index.map do |val, idx|
            t = types.is_a?(Array) ? types[idx] : types
            next val if t.nil? || val.nil?

            case t.to_sym
            when :string, :text
              val.to_s
            when :integer
              val.to_i
            when :float
              val.to_f
            when :boolean
              coerce_boolean(val)
            else
              val
            end
          end
        end

        def coerce_boolean(val)
          return val if val == true || val == false
          return val != 0 if val.is_a?(Numeric)

          token = val.to_s.strip.downcase
          return false if token.empty? || token == "false" || token == "0"

          true
        end

        def parse_list_formula(formula)
          stripped = formula.to_s.strip
          if stripped.start_with?('"') && stripped.end_with?('"') && stripped.length >= 2
            return stripped[1..-2].split(",").map(&:strip)
          end

          # Range or formula reference (e.g. "=Sheet2!$A$1:$A$10", "Sheet2!$A$1:$A$10", "$A$1:$A$5")
          if stripped.start_with?("=") || stripped.include?("!") || stripped.include?(":")
            expr = stripped.start_with?("=") ? stripped : "=#{stripped}"
            return Oxcel.formula(expr)
          end

          stripped.split(",").map(&:strip)
        end
      end

      # caxlsx-compatible Workbook wrapper over `Oxcel::Workbook`.
      class Workbook
        attr_reader :worksheets

        def initialize(oxcel_workbook, constant_memory: true)
          @oxcel_workbook = oxcel_workbook
          @constant_memory = constant_memory
          @styles = Styles.new(oxcel_workbook)
          @worksheets = []
        end

        def styles
          yield @styles if block_given?
          @styles
        end

        def add_worksheet(name: nil, constant_memory: @constant_memory)
          oxcel_sheet = @oxcel_workbook.add_sheet(name, constant_memory: constant_memory)
          ws = Worksheet.new(oxcel_sheet, constant_memory: constant_memory)
          @worksheets << ws
          yield ws if block_given?
          ws
        end
      end

      # caxlsx-compatible Package entry point (`Oxcel::Compat::Caxlsx::Package.new`).
      class Package
        attr_accessor :use_shared_strings, :use_autowidth
        attr_reader :workbook

        def initialize(constant_memory: true, escape_formulas: nil)
          @oxcel_workbook = Oxcel::Workbook.new(
            constant_memory: constant_memory,
            escape_formulas: escape_formulas
          )
          @workbook = Workbook.new(@oxcel_workbook, constant_memory: constant_memory)
          @use_shared_strings = false
          @use_autowidth = false
        end

        def serialize(path)
          apply_autowidth_if_enabled
          @oxcel_workbook.save(path.to_s)
          true
        end

        def to_stream
          apply_autowidth_if_enabled
          StringIO.new(@oxcel_workbook.to_bytes)
        end

        private

        def apply_autowidth_if_enabled
          return unless @use_autowidth

          @workbook.worksheets.each(&:_oxcel_apply_autowidth)
        end
      end
    end
  end
end
