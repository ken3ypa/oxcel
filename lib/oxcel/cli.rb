# frozen_string_literal: true

require "csv"
require "optparse"
require_relative "../oxcel"

module Oxcel
  # Command-line interface for inspecting, previewing, diffing, and converting spreadsheets.
  class CLI
    def self.run(argv = ARGV, stdout: $stdout, stderr: $stderr)
      new(stdout: stdout, stderr: stderr).run(argv)
    end

    def initialize(stdout: $stdout, stderr: $stderr)
      @stdout = stdout
      @stderr = stderr
    end

    def run(argv)
      args = argv.dup
      command = args.shift

      case command
      when nil, "help", "-h", "--help"
        print_help
        0
      when "version", "-v", "--version"
        @stdout.puts("oxcel #{Oxcel::VERSION}")
        0
      when "inspect"
        run_inspect(args)
      when "head"
        run_head(args)
      when "diff"
        run_diff(args)
      when "to-csv"
        run_to_csv(args)
      else
        @stderr.puts("Unknown command: #{command}")
        @stderr.puts("Run `oxcel help` for available commands.")
        2
      end
    rescue Interrupt
      130
    rescue Errno::EPIPE
      0
    rescue Oxcel::Error, OptionParser::ParseError, ArgumentError, IndexError => error
      @stderr.puts("Error: #{error.message}")
      2
    end

    private

    def print_help
      @stdout.puts <<~USAGE
        oxcel #{Oxcel::VERSION} - Fast Rust-backed spreadsheet CLI

        Usage:
          oxcel inspect [--password-env VAR] <file>               Show sheets, dimensions, merged regions, and formulas
          oxcel head [-n 20] [-s SHEET] [--expand-merged] [--password-env VAR] <file>
                                                                  Preview leading rows as a table
          oxcel diff [--tolerance N] [--formulas] [--merged] <left> <right>
                                                                  Compare two workbooks (exit 1 if different)
          oxcel to-csv [-s SHEET] [--expand-merged] [--password-env VAR] <file>
                                                                  Stream a sheet to CSV on stdout
          oxcel version                                           Print oxcel version
      USAGE
    end

    def run_inspect(args)
      format = nil
      password_env = nil
      show_help = false
      parser = OptionParser.new do |opts|
        opts.banner = "Usage: oxcel inspect [options] <file>"
        opts.on("-f", "--format FORMAT", "Explicit format (xlsx, xlsm, xlsb, xls, ods)") { |val| format = val }
        opts.on("--password-env VAR", "Read decryption password from environment variable") { |val| password_env = val }
        opts.on("-h", "--help", "Show help for inspect") { show_help = true }
      end
      parser.parse!(args)
      if show_help
        @stdout.puts(parser.to_s)
        return 0
      end
      path = args.shift
      raise ArgumentError, "file path is required" if path.nil?
      raise ArgumentError, "unexpected arguments: #{args.join(' ')}" unless args.empty?

      Oxcel.open(path, format: format, password: resolve_password_env(password_env)) do |reader|
        metadata = reader.sheets_metadata
        @stdout.puts("File: #{path}")
        @stdout.puts("Sheets (#{metadata.size}):")
        metadata.each_with_index do |sheet_meta, index|
          name = sheet_meta[:name]
          if sheet_meta[:type] == :worksheet
            rows, cols = reader.dimensions(name)
            merged_count = reader.merged_regions(name).size
            formula_count = reader.formulas(name).size
            @stdout.puts(
              "  [#{index}] #{name} (#{sheet_meta[:visibility]}, #{sheet_meta[:type]}) " \
              "rows=#{rows} cols=#{cols} merged=#{merged_count} formulas=#{formula_count}"
            )
          else
            @stdout.puts("  [#{index}] #{name} (#{sheet_meta[:visibility]}, #{sheet_meta[:type]})")
          end
        end
      end
      0
    end

    def run_head(args)
      limit = 20
      sheet = nil
      format = nil
      password_env = nil
      expand_merged = false
      show_help = false

      parser = OptionParser.new do |opts|
        opts.banner = "Usage: oxcel head [options] <file>"
        opts.on("-n", "--rows COUNT", Integer, "Number of rows to preview (default: 20)") { |val| limit = val }
        opts.on("-s", "--sheet SHEET", "Sheet name or 0-based index") { |val| sheet = val }
        opts.on("-f", "--format FORMAT", "Explicit format") { |val| format = val }
        opts.on("--password-env VAR", "Read decryption password from environment variable") { |val| password_env = val }
        opts.on("--expand-merged", "Expand merged cell values across merged ranges") { expand_merged = true }
        opts.on("-h", "--help", "Show help for head") { show_help = true }
      end
      parser.parse!(args)
      if show_help
        @stdout.puts(parser.to_s)
        return 0
      end
      raise ArgumentError, "rows count must be >= 0" if limit < 0

      path = args.shift
      raise ArgumentError, "file path is required" if path.nil?
      raise ArgumentError, "unexpected arguments: #{args.join(' ')}" unless args.empty?

      rows = Oxcel.open(path, format: format, password: resolve_password_env(password_env)) do |reader|
        resolved_sheet = resolve_cli_sheet(reader, sheet)
        validate_cli_sheet!(reader, resolved_sheet)
        return 0 if limit == 0

        reader.each_row(
          resolved_sheet,
          coerce_integers: true,
          expand_merged: expand_merged
        ).first(limit)
      end

      if rows.empty?
        @stdout.puts("(empty sheet)")
        return 0
      end

      formatted = rows.map do |row|
        row.map { |cell| cell.nil? ? "" : sanitize_preview_cell(cell.to_s) }
      end
      col_count = formatted.map(&:size).max || 0
      widths = Array.new(col_count, 1)
      formatted.each do |row|
        row.each_with_index do |text, col_idx|
          w = display_width(text)
          widths[col_idx] = w if w > widths[col_idx]
        end
      end

      formatted.each_with_index do |row, row_idx|
        line = widths.each_with_index.map do |width, col_idx|
          pad_display(row[col_idx] || "", width)
        end.join(" | ")
        @stdout.puts(line)
        if row_idx == 0 && formatted.size > 1
          @stdout.puts(widths.map { |width| "-" * [width, 1].max }.join("-+-"))
        end
      end
      0
    end

    def run_diff(args)
      tolerance = 0.0
      max_diffs = 100
      check_formulas = false
      check_merged = false
      show_help = false

      parser = OptionParser.new do |opts|
        opts.banner = "Usage: oxcel diff [options] <left> <right>"
        opts.on("--tolerance FLOAT", Float, "Numeric tolerance (default: 0.0)") { |val| tolerance = val }
        opts.on("--max-diffs COUNT", Integer, "Maximum differences to report (default: 100)") { |val| max_diffs = val }
        opts.on("--formulas", "Also compare formula expressions") { check_formulas = true }
        opts.on("--merged", "Also compare merged cell regions") { check_merged = true }
        opts.on("-h", "--help", "Show help for diff") { show_help = true }
      end
      parser.parse!(args)
      if show_help
        @stdout.puts(parser.to_s)
        return 0
      end
      if !tolerance.finite? || tolerance < 0.0
        raise ArgumentError, "tolerance must be a finite number >= 0"
      end
      raise ArgumentError, "max-diffs must be >= 0" if max_diffs < 0
      left = args.shift
      right = args.shift
      raise ArgumentError, "two file paths are required" if left.nil? || right.nil?
      raise ArgumentError, "unexpected arguments: #{args.join(' ')}" unless args.empty?

      result = Oxcel.diff(
        left,
        right,
        tolerance: tolerance,
        max_diffs: max_diffs,
        check_formulas: check_formulas,
        check_merged: check_merged
      )
      @stdout.puts(result.to_s)
      result.identical? ? 0 : 1
    end

    def run_to_csv(args)
      sheet = nil
      format = nil
      password_env = nil
      expand_merged = false
      show_help = false

      parser = OptionParser.new do |opts|
        opts.banner = "Usage: oxcel to-csv [options] <file>"
        opts.on("-s", "--sheet SHEET", "Sheet name or 0-based index") { |val| sheet = val }
        opts.on("-f", "--format FORMAT", "Explicit format") { |val| format = val }
        opts.on("--password-env VAR", "Read decryption password from environment variable") { |val| password_env = val }
        opts.on("--expand-merged", "Expand merged cell values across merged ranges") { expand_merged = true }
        opts.on("-h", "--help", "Show help for to-csv") { show_help = true }
      end
      parser.parse!(args)
      if show_help
        @stdout.puts(parser.to_s)
        return 0
      end
      path = args.shift
      raise ArgumentError, "file path is required" if path.nil?
      raise ArgumentError, "unexpected arguments: #{args.join(' ')}" unless args.empty?

      Oxcel.open(path, format: format, password: resolve_password_env(password_env)) do |reader|
        resolved_sheet = resolve_cli_sheet(reader, sheet)
        reader.each_row(
          resolved_sheet,
          coerce_integers: true,
          expand_merged: expand_merged
        ) do |row|
          @stdout.write(CSV.generate_line(row.map { |cell| cell.is_a?(CellError) ? cell.code : cell }))
        end
      end
      0
    end

    def resolve_cli_sheet(reader, raw)
      return nil if raw.nil?
      return raw if reader.sheet_names.include?(raw)
      return raw.to_i if raw.match?(/\A\d+\z/)

      raw
    end

    def validate_cli_sheet!(reader, resolved)
      names = reader.sheet_names
      if resolved.nil?
        raise Oxcel::Error, "workbook has no sheets" if names.empty?

        return
      end
      if resolved.is_a?(Integer)
        names.fetch(resolved)
      elsif !names.include?(resolved)
        raise IndexError, "sheet #{resolved.inspect} not found"
      end
    end

    def resolve_password_env(var_name)
      return nil if var_name.nil?

      value = ENV[var_name]
      raise ArgumentError, "environment variable #{var_name.inspect} is not set" if value.nil?

      value
    end

    def sanitize_preview_cell(text)
      text
        .gsub("\r\n", '\n')
        .gsub("\n", '\n')
        .gsub("\r", '\r')
        .gsub("\t", '\t')
        .gsub(/[\u0000-\u001f\u007f-\u009f]/) { |ch| format('\x%02x', ch.ord) }
        .gsub(/[\u2028\u2029\u202a-\u202e\u2066-\u2069]/) { |ch| format('\u%04x', ch.ord) }
    end

    def display_width(text)
      width = 0
      text.each_char do |ch|
        next if ch.match?(/\A[\p{Mn}\p{Me}\p{Cf}]\z/)

        width += wide_codepoint?(ch.ord) ? 2 : 1
      end
      width
    end

    def pad_display(text, target_width)
      pad = target_width - display_width(text)
      pad > 0 ? "#{text}#{' ' * pad}" : text
    end

    def wide_codepoint?(cp)
      (cp >= 0x1100 && cp <= 0x115F) ||
        (cp >= 0x231A && cp <= 0x231B) ||
        (cp >= 0x23E9 && cp <= 0x23F3) ||
        (cp >= 0x2600 && cp <= 0x27BF) ||
        cp == 0x2B50 ||
        cp == 0x2B55 ||
        (cp >= 0x2E80 && cp <= 0x303E) ||
        (cp >= 0x3041 && cp <= 0x33FF) ||
        (cp >= 0x3400 && cp <= 0x4DBF) ||
        (cp >= 0x4E00 && cp <= 0x9FFF) ||
        (cp >= 0xAC00 && cp <= 0xD7A3) ||
        (cp >= 0xF900 && cp <= 0xFAFF) ||
        (cp >= 0xFF01 && cp <= 0xFF60) ||
        (cp >= 0xFFE0 && cp <= 0xFFE6) ||
        (cp >= 0x1F300 && cp <= 0x1FAFF) ||
        (cp >= 0x20000 && cp <= 0x3FFFD)
    end
  end
end
