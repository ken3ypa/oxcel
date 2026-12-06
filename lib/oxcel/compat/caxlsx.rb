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
          r1, c1, r2, c2 = Oxcel::A1.parse_range(range_str)
          [r1 <= r2 ? r1 : r2, c1 <= c2 ? c1 : c2, r1 <= r2 ? r2 : r1, c1 <= c2 ? c2 : c1]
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
              out[:underline] = case v
                                when true then :single
                                when false, nil then false
                                else normalize_border_style(v)
                                end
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
            when :border_top, :border_bottom, :border_left, :border_right
              out[k] = normalize_border_style(v)
            when :border_color
              out[:border_color] = A1Ref.normalize_color(v)
            when :align, :valign, :text_wrap, :shrink, :indent, :rotation
              out[k] = v
            else
              warn "[oxcel/compat/caxlsx] unsupported style option: #{k.inspect} (ignored)"
            end
          end
          out
        end

        def translate_alignment(align_hash, out)
          if align_hash.key?(:horizontal)
            h = align_hash[:horizontal]
            out[:align] = case h.to_s
                          when "centerContinuous", "center_continuous" then :center_across
                          else h
                          end
          end
          out[:valign] = align_hash[:vertical] if align_hash.key?(:vertical)
          out[:text_wrap] = !!align_hash[:wrap_text] if align_hash.key?(:wrap_text)
          out[:indent] = align_hash[:indent] if align_hash.key?(:indent)
          if align_hash.key?(:text_rotation)
            rot = align_hash[:text_rotation]
            out[:rotation] = if rot == 255
                               270
                             elsif rot.is_a?(Integer) && rot >= 91 && rot <= 180
                               -(rot - 90)
                             else
                               rot
                             end
          end
          out[:shrink] = !!align_hash[:shrink_to_fit] if align_hash.key?(:shrink_to_fit)
        end

        def normalize_border_style(style)
          return nil if style.nil?

          style.to_s.gsub(/([a-z])([A-Z])/, '\1_\2').downcase.to_sym
        end

        def translate_border(border_opt, out)
          return if border_opt.nil? || border_opt == false

          if border_opt.is_a?(Array)
            border_opt.each { |item| translate_border(item, out) }
          elsif border_opt.is_a?(Hash)
            style = normalize_border_style(border_opt[:style] || :thin)
            edges = border_opt[:edges]
            if edges.nil?
              out[:border] = style
            else
              Array(edges).each do |edge|
                case edge.to_sym
                when :top then out[:border_top] = style
                when :bottom then out[:border_bottom] = style
                when :left then out[:border_left] = style
                when :right then out[:border_right] = style
                end
              end
            end
            out[:border_color] = A1Ref.normalize_color(border_opt[:color]) if border_opt[:color]
          else
            out[:border] = normalize_border_style(border_opt)
          end
        end
      end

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
          @pane = nil
        end

        def pane
          @pane ||= Pane.new
          yield @pane if block_given?
          @pane
        end

        private

        def apply_pane
          return if @pane.nil?
          return if @pane.state == :split

          if @pane.state == :frozen || (@pane.y_split && @pane.y_split > 0) || (@pane.x_split && @pane.x_split > 0)
            @oxcel_sheet.freeze_panes(@pane.y_split.to_i, @pane.x_split.to_i)
          end
        end
      end

      class Worksheet
        attr_reader :name

        def initialize(oxcel_sheet, constant_memory: true)
          @oxcel_sheet = oxcel_sheet
          @name = oxcel_sheet.name
          @constant_memory = constant_memory
          @written_cells = constant_memory ? nil : {}
          @last_row_idx = nil
          @last_row_cells = nil
          @has_manual_widths = false
        end

        def row_count
          @oxcel_sheet.row_count
        end

        def add_row(values = [], style: nil, types: nil, height: nil)
          coerced = types.nil? ? values : coerce_values(values, types)
          row_idx = @oxcel_sheet.row_count
          @oxcel_sheet.row_height(row_idx, height) if height

          row_entries = {}
          coerced.each_with_index do |val, col_idx|
            cell_style = style.is_a?(Array) ? style[col_idx] : style
            unwrapped_val, unwrapped_style = unwrap_cell_entry(val, cell_style)
            entry = [unwrapped_val, unwrapped_style]
            row_entries[col_idx] = entry
            @written_cells[[row_idx, col_idx]] = entry if @written_cells
          end
          @last_row_idx = row_idx
          @last_row_cells = row_entries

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
            if !text.nil?
              @oxcel_sheet.write_cell(r1, c1, text.to_s, style: style)
              @written_cells[[r1, c1]] = [text.to_s, style] if @written_cells
            elsif !style.nil?
              cached = @written_cells ? @written_cells[[r1, c1]] : (@last_row_idx == r1 ? @last_row_cells&.[](c1) : nil)
              val = cached ? cached[0] : ""
              @oxcel_sheet.write_cell(r1, c1, val, style: style)
              @written_cells[[r1, c1]] = [val, style] if @written_cells
            end
            return self
          end
          if text.nil?
            cached = @written_cells ? @written_cells[[r1, c1]] : (@last_row_idx == r1 ? @last_row_cells&.[](c1) : nil)
            cached_val = cached ? cached[0] : nil
            resolved_style = style.nil? ? cached&.dig(1) : style
            if (!@constant_memory || (r1 == r2 && @last_row_idx == r1)) && !cached_val.nil? && !cached_val.is_a?(String)
              @oxcel_sheet.merge_range(r1, c1, r2, c2, "", style: resolved_style)
              @oxcel_sheet.write_cell(r1, c1, cached_val, style: resolved_style)
              @written_cells[[r1, c1]] = [cached_val, resolved_style] if @written_cells
              return self
            end
            resolved_text = cached_val.nil? ? "" : cached_val.to_s
          else
            resolved_text = text.to_s
            resolved_style = style
          end
          @oxcel_sheet.merge_range(r1, c1, r2, c2, resolved_text, style: resolved_style)
          @written_cells[[r1, c1]] = [resolved_text, resolved_style] if @written_cells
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
              input_title: opts[:promptTitle] || opts["promptTitle"] || opts[:prompt_title] || opts["prompt_title"],
              input_message: opts[:prompt] || opts["prompt"],
              error_message: opts[:error] || opts["error"]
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

        def _oxcel_apply_pane
          @sheet_view&.send(:apply_pane)
        end

        def unwrap_cell_entry(val, fallback_style)
          cur_val = val
          cur_style = fallback_style
          depth = 0
          while cur_val.is_a?(Oxcel::Cell) && depth < 16
            cur_style = cur_val.style unless cur_val.style.nil?
            cur_val = cur_val.value
            depth += 1
          end
          [cur_val, cur_style]
        end

        def coerce_values(values, types)
          values.each_with_index.map do |val, idx|
            t = types.is_a?(Array) ? types[idx] : types
            next val if t.nil? || val.nil?

            if val.is_a?(Oxcel::Cell)
              inner, cell_style = unwrap_cell_entry(val, nil)
              next val if inner.nil?

              coerced_inner = coerce_single_value(inner, t)
              Oxcel::Cell.new(coerced_inner, style: cell_style)
            else
              coerce_single_value(val, t)
            end
          end
        end

        def coerce_single_value(val, type)
          case type.to_sym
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

          if stripped.start_with?("=") ||
             stripped.match?(/\A(?:'(?:[^']|'')+'|[^!:,]+)!/) ||
             stripped.match?(/\A\$?[A-Za-z]{1,3}\$?\d+:\$?[A-Za-z]{1,3}\$?\d+\z/)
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
          yield self if block_given?
        end

        def serialize(path)
          prepare_worksheets_for_save
          target = path.respond_to?(:to_path) ? path.to_path.to_s : path.to_s
          @oxcel_workbook.save(target)
          true
        end

        def to_stream
          prepare_worksheets_for_save
          StringIO.new(@oxcel_workbook.to_bytes)
        end

        private

        def prepare_worksheets_for_save
          @workbook.worksheets.each do |ws|
            ws.send(:_oxcel_apply_pane)
            ws._oxcel_apply_autowidth if @use_autowidth
          end
        end
      end
    end
  end
end
