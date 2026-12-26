# frozen_string_literal: true

require "minitest/autorun"
require "csv"
require "date"
require "stringio"
require "tempfile"
require "time"
require "oxcel"
require "oxcel/cli"
require "oxcel/testing"

class V07ErgonomicsTest < Minitest::Test
  include Oxcel::Testing::MinitestAssertions

  def test_to_csv_auto_padding_and_time_format_and_custom_formatter
    ts = Time.utc(2026, 4, 1, 9, 30, 0)
    bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Schedule") do |s|
        s.add_row([nil, "Name", "At"])
        s.add_row([nil, "Alice", ts, "Extra"])
        s.add_row([nil, "Bob"])
      end
    end

    Oxcel.open_bytes(bytes) do |reader|
      csv_iso = reader.to_csv(
        "Schedule",
        preserve_leading_empty: true,
        pad_to: :auto,
        time_format: :iso8601
      )
      parsed = CSV.parse(csv_iso)
      assert_equal [4, 4, 4], parsed.map(&:length)
      assert_equal [nil, "Name", "At", nil], parsed[0]
      assert_equal [nil, "Alice", "2026-04-01T09:30:00Z", "Extra"], parsed[1]
      assert_equal [nil, "Bob", nil, nil], parsed[2]

      csv_strftime = reader.to_csv("Schedule", pad_to: :auto, time_format: "%Y/%m/%d %H:%M")
      parsed_strftime = CSV.parse(csv_strftime)
      assert_equal "2026/04/01 09:30", parsed_strftime[1][1]

      io = StringIO.new
      custom = ->(cell) { cell.is_a?(Time) ? cell.strftime("%H:%M") : cell }
      reader.to_csv("Schedule", io: io, pad_to: :auto, format_cell: custom)
      parsed_custom = CSV.parse(io.string)
      assert_equal "09:30", parsed_custom[1][1]

      assert_raises(ArgumentError) { reader.to_csv("Schedule", pad_to: :invalid) }
      assert_raises(ArgumentError) { reader.to_csv("Schedule", time_format: :invalid) }
      assert_raises(ArgumentError) { reader.to_csv("Schedule", format_cell: "not_callable") }
    end
  end

  def test_column_and_cell_formats_inspection_and_testing_helpers
    [false, true].each do |cm|
      bytes = Oxcel.to_bytes(constant_memory: cm) do |wb|
        date_style = wb.add_style(num_format: "yyyy-mm-dd")
        money_style = wb.add_style(num_format: "#,##0")
        wb.add_sheet("Codes") do |s|
          s.column_style(1, { num_format: "@" })
          s.add_row(["Date", "Code", "Amount"])
          s.add_row([Date.new(2026, 12, 26), "00123", 1200], styles: [date_style, nil, money_style])
        end
      end

      Oxcel.open_bytes(bytes) do |reader|
        assert_equal({ 1 => "@" }, reader.column_formats("Codes"))
        cell_fmts = reader.cell_formats("Codes")
        assert_equal "yyyy-mm-dd", cell_fmts[[1, 0]]
        assert_equal "#,##0", cell_fmts[[1, 2]]
      end

      Tempfile.create(["oxcel_fmt", ".xlsx"]) do |f|
        f.binmode
        f.write(bytes)
        f.flush
        Oxcel.open(f.path) do |reader|
          assert_equal({ 1 => "@" }, reader.column_formats("Codes"))
          assert_equal "yyyy-mm-dd", reader.cell_formats("Codes")[[1, 0]]
        end
      end

      assert_xlsx_column_format(bytes, 1, "@", sheet: "Codes")
      assert_xlsx_cell_format(bytes, 1, 0, "yyyy-mm-dd", sheet: "Codes")
      assert_xlsx_cell_format(bytes, 1, 2, "#,##0", sheet: "Codes")

      matcher = Oxcel::Testing::SheetMatcher.new("Codes")
        .with_column_format(1, "@")
        .with_cell_format(1, 0, "yyyy-mm-dd")
      assert matcher.matches?(bytes), matcher.failure_message

      failing = Oxcel::Testing::SheetMatcher.new("Codes").with_column_format(1, "0")
      refute failing.matches?(bytes)
      assert_includes failing.failure_message, "column 1 format"
    end
  end

  def test_add_row_types_coercion_across_modes
    [false, true].each do |cm|
      bytes = Oxcel.to_bytes(constant_memory: cm) do |wb|
        bold = wb.add_style(bold: true)
        wb.add_sheet("Typed") do |s|
          s.add_row(["001", "60", "3.5", "true", "keep"], types: %i[string integer float boolean auto])
          s.add_row([123, "not_an_int", "not_a_float", "false", Oxcel.cell("42", style: bold)], types: %i[string integer float boolean integer])
          s.add_rows([[10, 20], [30, 40]], types: :string)
          s.stream([["5", "1.25"]], types: %i[integer float])
        end
      end

      rows = Oxcel.open_bytes(bytes) { |r| r.read("Typed", coerce_integers: true) }
      assert_equal ["001", 60, 3.5, true, "keep"], rows[0]
      assert_equal ["123", "not_an_int", "not_a_float", false, 42], rows[1]
      assert_equal ["10", "20", nil, nil, nil], rows[2]
      assert_equal ["30", "40", nil, nil, nil], rows[3]
      assert_equal [5, 1.25, nil, nil, nil], rows[4]
    end

    assert_raises(ArgumentError) do
      Oxcel.to_bytes do |wb|
        wb.add_sheet("Bad") { |s| s.add_row(["1"], types: :unknown) }
      end
    end
  end

  def test_sheet_not_found_and_row_limit_errors_inherit_from_oxcel_error
    bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Only") do |s|
        s.add_row(%w[id name])
        s.add_row([1, "a"])
        s.add_row([2, "b"])
        s.add_row([3, "c"])
      end
    end

    assert_operator Oxcel::SheetNotFoundError, :<, Oxcel::Error
    assert_operator Oxcel::RowLimitError, :<, Oxcel::Error

    Oxcel.open_bytes(bytes) do |reader|
      assert_raises(Oxcel::SheetNotFoundError) { reader.read(5) }
      assert_raises(Oxcel::SheetNotFoundError) { reader.each_row(5).to_a }

      assert_equal 4, reader.each_row("Only", max_rows: 4).to_a.size
      assert_raises(Oxcel::RowLimitError) { reader.each_row("Only", max_rows: 3).to_a }

      assert_equal 3, reader.each_hash("Only", max_rows: 3).to_a.size
      assert_raises(Oxcel::RowLimitError) { reader.each_hash("Only", max_rows: 2).to_a }

      assert_raises(ArgumentError) { reader.each_row("Only", max_rows: -1).to_a }
      assert_raises(ArgumentError) { reader.each_hash("Only", max_rows: -1).to_a }
    end

    Tempfile.create(["oxcel_limit", ".xlsx"]) do |f|
      f.binmode
      f.write(bytes)
      f.flush
      assert_equal 4, Oxcel.each_row(f.path, max_rows: 4).to_a.size
      assert_raises(Oxcel::RowLimitError) { Oxcel.each_row(f.path, max_rows: 2).to_a }
      assert_equal 3, Oxcel.each_hash(f.path, max_rows: 3).to_a.size
      assert_raises(Oxcel::RowLimitError) { Oxcel.each_hash(f.path, max_rows: 2).to_a }
    end
  end

  def test_cli_to_csv_supports_pad_auto_preserve_leading_empty_and_time_format
    ts = Time.utc(2026, 4, 1, 9, 30, 0)
    bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Data") do |s|
        s.add_row([nil, "Name", "At"])
        s.add_row([nil, "Alice", ts, "Extra"])
      end
    end

    Tempfile.create(["oxcel_cli_csv", ".xlsx"]) do |f|
      f.binmode
      f.write(bytes)
      f.flush
      out = StringIO.new
      err = StringIO.new
      code = Oxcel::CLI.run(
        ["to-csv", "--preserve-leading-empty", "--pad-auto", "--time-format", "iso8601", f.path],
        stdout: out,
        stderr: err
      )
      assert_equal 0, code, err.string
      rows = CSV.parse(out.string)
      assert_equal [nil, "Name", "At", nil], rows[0]
      assert_equal [nil, "Alice", "2026-04-01T09:30:00Z", "Extra"], rows[1]
    end
  end
end
