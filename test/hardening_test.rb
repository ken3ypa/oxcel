# frozen_string_literal: true

require "minitest/autorun"
require "date"
require "stringio"
require "tempfile"
require "oxcel"
require "oxcel/compat/caxlsx"
require "oxcel/compat/roo"

class HardeningTest < Minitest::Test
  FIXTURES_DIR = File.expand_path("fixtures", __dir__)

  def teardown
    Oxcel.reset_config!
  end

  def fixture_path(name)
    File.join(FIXTURES_DIR, name)
  end

  def test_multi_format_fixtures_ods_xlsm_xlsb_xls_and_extensionless_magic
    # ODS (with non-empty and empty sheets)
    Oxcel.open(fixture_path("sample.ods")) do |reader|
      assert_equal %w[Orders Empty], reader.sheet_names
      assert_equal [3, 4], reader.dimensions("Orders")
      assert_equal [0, 0], reader.dimensions("Empty")
      rows = reader.read("Orders", coerce_integers: true)
      assert_equal ["ID", "Name", "Amount", "Paid"], rows[0]
      assert_equal [1, "抹茶ラテ", 580.5, true], rows[1]
      assert_equal [2, "Coffee", 400, false], rows[2]
      assert_equal [], reader.read("Empty")
    end

    # XLSM
    Oxcel.open(fixture_path("sample.xlsm")) do |reader|
      assert_equal ["MacroSheet"], reader.sheet_names
      assert_equal [2, 2], reader.dimensions("MacroSheet")
      assert_equal [["Key", "Value"], ["enabled", 42]], reader.each_row("MacroSheet", coerce_integers: true).to_a
    end

    # XLSB (with O(1) streaming & O(1) dimensions)
    Oxcel.open(fixture_path("sample.xlsb")) do |reader|
      assert_equal ["BinarySheet"], reader.sheet_names
      assert_equal [2, 3], reader.dimensions("BinarySheet")
      expected = [["Name", "Score", "Active"], ["Alice", 95.5, true]]
      assert_equal expected, reader.read("BinarySheet", coerce_integers: true)
      assert_equal expected, reader.each_row("BinarySheet", coerce_integers: true).to_a
    end

    # XLS (legacy BIFF8) + extensionless Tempfile magic-byte detection
    xls_bytes = File.binread(fixture_path("sample.xls"))
    Tempfile.create("legacy_upload", binmode: true) do |tmp|
      tmp.write(xls_bytes)
      tmp.flush
      assert_equal [["Item", "Price"], ["Tea", 350]], Oxcel.read(tmp.path, coerce_integers: true)
    end
  end

  def test_broken_dimension_header_and_excel_cell_errors
    Oxcel.open(fixture_path("broken_dimension_and_errors.xlsx")) do |reader|
      assert_equal [3, 4], reader.dimensions("EdgeCases")

      read_rows = reader.read("EdgeCases", coerce_integers: true)
      stream_rows = reader.each_row("EdgeCases", coerce_integers: true).to_a
      assert_equal read_rows, stream_rows

      div0 = read_rows[1][1]
      na = read_rows[1][2]
      plain = read_rows[1][3]

      assert_instance_of Oxcel::ErrorValue, div0
      assert_equal "#DIV/0!", div0.code
      assert_equal "#DIV/0!", div0.to_s
      assert_equal Oxcel::ErrorValue.new("#DIV/0!"), div0
      assert_equal Oxcel::ErrorValue.new("#DIV/0!").hash, div0.hash
      assert_includes div0.inspect, "#DIV/0!"

      assert_equal Oxcel::ErrorValue.new("#N/A"), na
      assert_equal Oxcel::ErrorValue.new("#REF!"), read_rows[2][1]
      assert_equal Oxcel::ErrorValue.new("#NAME?"), read_rows[2][2]

      # Plain text "#DIV/0!" is kept distinct from real Excel error cells
      assert_instance_of String, plain
      assert_equal "#DIV/0!", plain
      refute_equal div0, plain
    end
  end

  def test_date_1904_system_and_millisecond_time_roundtrip
    rows = Oxcel.read(fixture_path("date_1904.xlsx"))
    assert_equal Date.new(2026, 12, 6), rows[1][0]

    timestamp = Time.utc(2026, 12, 6, 9, 30, 15, 500_000)
    bytes = Oxcel.to_bytes do |workbook|
      workbook.add_sheet("Times") do |sheet|
        sheet.add_row([timestamp])
      end
    end

    restored = Oxcel.open_bytes(bytes).read[0][0]
    assert_instance_of Time, restored
    assert_in_delta timestamp.to_f, restored.to_f, 0.002
  end

  def test_enumerator_auto_closes_reader_on_early_break
    Tempfile.create(["fd_leak", ".xlsx"]) do |tmp|
      Oxcel.write(tmp.path) do |workbook|
        workbook.add_sheet("Data") do |sheet|
          sheet.add_row(%w[id name])
          20.times { |idx| sheet.add_row([idx + 1, "Row #{idx + 1}"]) }
        end
      end

      opened_readers = []
      Oxcel.singleton_class.alias_method(:_orig_open_for_test, :open)
      Oxcel.singleton_class.remove_method(:open)
      Oxcel.singleton_class.define_method(:open) do |path_or_io, format: nil, password: nil, &block|
        _orig_open_for_test(path_or_io, format: format, password: password) do |reader|
          opened_readers << reader
          block.call(reader)
        end
      end

      begin
        first_two_rows = Oxcel.each_row(tmp.path, coerce_integers: true).first(2)
        assert_equal 2, first_two_rows.size
        assert_equal 1, opened_readers.size
        assert opened_readers.last.closed?, "Reader must be closed immediately after Enumerator#first"

        first_two_hashes = Oxcel.each_hash(tmp.path, coerce_integers: true).first(2)
        assert_equal 2, first_two_hashes.size
        assert_equal 2, opened_readers.size
        assert opened_readers.last.closed?, "Reader must be closed immediately after each_hash#first"
      ensure
        Oxcel.singleton_class.remove_method(:open)
        Oxcel.singleton_class.alias_method(:open, :_orig_open_for_test)
        Oxcel.singleton_class.remove_method(:_orig_open_for_test)
      end
    end
  end

  def test_gvl_release_allows_concurrent_ruby_threads
    rows = Array.new(5_000) { |i| [i, "Customer #{i}", i * 1.5, true] }

    work_thread = Thread.new do
      bytes = Oxcel.to_bytes(constant_memory: true) do |workbook|
        workbook.add_sheet("Big") { |sheet| sheet.add_rows(rows) }
      end
      Oxcel.open_bytes(bytes) { |reader| reader.read("Big").size }
    end

    ticks = 0
    ticker = Thread.new do
      while work_thread.alive?
        ticks += 1
        Thread.pass
      end
    end

    assert_equal 5_000, work_thread.value
    ticker.join
    assert_operator ticks, :>=, 1
  end

  def test_escape_formulas_prevents_formula_injection
    bytes = Oxcel.to_bytes(escape_formulas: true) do |workbook|
      workbook.add_sheet("Safe") do |sheet|
        sheet.merge_range(0, 0, 0, 1, "=HYPERLINK(\"http://evil.example\")")
        sheet.add_row(["=1+1", "+cmd|' /C calc'!A0", "-2+3", "@SUM(1,2)", "\t=evil", "\r=evil", "normal"])
        sheet.add_row([10, 20, Oxcel.formula("=SUM(A3:B3)")])
      end
    end

    Oxcel.open_bytes(bytes) do |reader|
      rows = reader.read("Safe", coerce_integers: true)
      assert_equal "'=HYPERLINK(\"http://evil.example\")", rows[0][0]
      assert_equal "'=1+1", rows[1][0]
      assert_equal "'+cmd|' /C calc'!A0", rows[1][1]
      assert_equal "'-2+3", rows[1][2]
      assert_equal "'@SUM(1,2)", rows[1][3]
      assert_equal "'\t=evil", rows[1][4]
      assert_equal "'\r=evil", rows[1][5]
      assert_equal "normal", rows[1][6]
      assert_equal({ [2, 2] => "SUM(A3:B3)" }, reader.formulas("Safe"))
    end

    # Works via Oxcel::Exporter DSL as well
    exporter_class = Class.new do
      include Oxcel::Exporter
      sheet_name "Users"
      escape_formulas true
      column :name
    end
    res_bytes = exporter_class.new([{ name: "=CMD()" }]).to_bytes
    assert_equal [["name"], ["'=CMD()"]], Oxcel.read(StringIO.new(res_bytes))
  end

  def test_expand_merged_for_read_streaming_and_gc_stress
    bytes = Oxcel.to_bytes(constant_memory: false) do |workbook|
      workbook.add_sheet("Merged") do |sheet|
        sheet.merge_range(0, 0, 0, 2, "Section A")
        sheet.merge_range(1, 0, 3, 0, "Group 1")
        sheet.write_cell(1, 1, "Item 1")
        sheet.write_cell(1, 2, 100)
        sheet.write_cell(2, 1, "Item 2")
        sheet.write_cell(2, 2, 200)
        # Row 3 has no other physical cells beyond the vertical merge A2:A4
      end
    end

    Oxcel.open_bytes(bytes) do |reader|
      unexpanded = reader.read("Merged", coerce_integers: true)
      assert_equal ["Section A", nil, nil], unexpanded[0]
      assert_nil unexpanded[2][0]

      expanded_read = reader.read("Merged", coerce_integers: true, expand_merged: true)
      assert_equal ["Section A", "Section A", "Section A"], expanded_read[0]
      assert_equal ["Group 1", "Item 1", 100], expanded_read[1]
      assert_equal ["Group 1", "Item 2", 200], expanded_read[2]

      prev_stress = GC.stress
      streamed = []
      begin
        GC.stress = true
        reader.each_row("Merged", coerce_integers: true, expand_merged: true) { |row| streamed << row }
      ensure
        GC.stress = prev_stress
      end

      assert_equal ["Section A", "Section A", "Section A"], streamed[0]
      assert_equal ["Group 1", "Item 1", 100], streamed[1]
      assert_equal ["Group 1", "Item 2", 200], streamed[2]
      assert_equal ["Group 1", nil, nil], streamed[3]
    end
  end

  def test_note_options_and_formula_based_dropdown
    bytes = Oxcel.to_bytes do |workbook|
      workbook.add_sheet("Lists") do |sheet|
        sheet.add_row(["Open"])
        sheet.add_row(["Closed"])
        sheet.add_row(["Hold"])
      end
      workbook.add_sheet("Orders") do |sheet|
        sheet.add_row(%w[Item Status])
        sheet.add_row(["Hosting", "Open"])
        sheet.add_note(1, 0, "Check SLA", author: "OpsTeam", width: 240, height: 120)
        sheet.add_dropdown(1, 1, 10, 1, Oxcel.formula("=Lists!$A$1:$A$3"))
      end
    end

    assert_equal "PK\x03\x04".b, bytes.byteslice(0, 4)
    Oxcel.open_bytes(bytes) do |reader|
      assert_equal %w[Lists Orders], reader.sheet_names
      assert_equal [["Item", "Status"], ["Hosting", "Open"]], reader.read("Orders")
    end
  end

  def test_empty_sheet_safety_for_reader_and_roo_compat
    bytes = Oxcel.to_bytes do |workbook|
      workbook.add_sheet("Blank")
    end

    Oxcel.open_bytes(bytes) do |reader|
      assert_equal [0, 0], reader.dimensions("Blank")
      assert_equal [], reader.read("Blank")
      assert_equal [], reader.each_row("Blank").to_a
      assert_equal [], reader.each_hash("Blank").to_a
    end

    roo = Oxcel::Compat::Roo::Excelx.new(StringIO.new(bytes))
    sheet = roo.sheet("Blank")
    assert_nil sheet.first_row
    assert_nil sheet.last_row
    assert_nil sheet.first_column
    assert_nil sheet.last_column
    assert_equal [], sheet.row(1)
    assert_nil sheet.cell(1, 1)
    assert_equal [], sheet.each.to_a
    assert_equal [], sheet.each_row_streaming(pad_cells: true).to_a
    assert_equal [], sheet.parse(headers: true)
  end

  def test_compat_hardening_warnings_pad_cells_range_dropdown_and_missing_headers
    # Compat::Caxlsx warns on unsupported style/validation options and supports range formula1 + author/size
    pkg = Oxcel::Compat::Caxlsx::Package.new(constant_memory: false, escape_formulas: true)
    _out, err = capture_io do
      pkg.workbook.styles.add_style(b: true, unsupported_key: 123)
      pkg.workbook.add_worksheet(name: "Lists") { |sheet| sheet.add_row(%w[A B]) }
      pkg.workbook.add_worksheet(name: "Main") do |sheet|
        sheet.add_row(["=1+1", "A"])
        sheet.add_comment(ref: "A1", text: "Note", author: "Alice", width: 200, height: 100)
        sheet.add_data_validation("B1:B5", type: :list, formula1: "Lists!$A$1:$B$1")
        sheet.add_data_validation("A1:A5", type: :whole, operator: :between, formula1: "1", formula2: "10")
      end
    end
    assert_includes err, "unsupported style option: :unsupported_key"
    assert_includes err, "unsupported data validation options"
    bytes = pkg.to_stream.read
    assert_equal [["'=1+1", "A"]], Oxcel.read(StringIO.new(bytes), sheet: "Main")

    # Compat::Roo pad_cells: true & allow_missing_headers: true
    sparse_bytes = Oxcel.to_bytes do |workbook|
      workbook.add_sheet("Sparse") do |sheet|
        sheet.add_row(%w[Name Code Note])
        sheet.add_row(["Tokyo"])
      end
    end

    roo = Oxcel::Compat::Roo::Excelx.new(StringIO.new(sparse_bytes))
    sheet = roo.sheet("Sparse")

    unpadded = sheet.each_row_streaming(offset: 1, pad_cells: false).to_a
    assert_equal 1, unpadded[0].size

    padded = sheet.each_row_streaming(offset: 1, pad_cells: true).to_a
    assert_equal 3, padded[0].size
    assert_equal ["Tokyo", nil, nil], padded[0].map(&:value)
    assert_equal [2, 3], padded[0][2].coordinate

    parsed = sheet.parse(name: "Name", missing_col: "NonExistent", allow_missing_headers: true)
    assert_equal [{ name: "Tokyo", missing_col: nil }], parsed
  end
end
