# frozen_string_literal: true

require "minitest/autorun"
require "date"
require "stringio"
require "tempfile"
require "oxcel"

class PolishTest < Minitest::Test
  def teardown
    Oxcel.reset_config!
  end

  def test_global_configuration_and_reset
    assert_equal false, Oxcel.config.coerce_integers
    assert_equal false, Oxcel.config.constant_memory
    assert_equal "yyyy-mm-dd", Oxcel.config.default_date_format

    Oxcel.configure do |c|
      c.coerce_integers = true
      c.constant_memory = true
      c.default_date_format = "yyyy/mm/dd"
    end

    bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Configured") do |s|
        s.add_row([1, Date.new(2026, 12, 6)])
      end
    end

    # Inherits global coerce_integers: true automatically
    rows = Oxcel.read(StringIO.new(bytes))
    assert_equal 1, rows[0][0]
    assert_instance_of Integer, rows[0][0]
    assert_equal Date.new(2026, 12, 6), rows[0][1]

    # Per-call override wins over global config
    float_rows = Oxcel.read(StringIO.new(bytes), coerce_integers: false)
    assert_instance_of Float, float_rows[0][0]

    Oxcel.reset_config!
    assert_equal false, Oxcel.config.coerce_integers
    assert_includes Oxcel.config.inspect, "Oxcel::Configuration"
  end

  def test_reader_close_enumerable_and_block_auto_close
    bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Items") do |s|
        s.add_row(%w[ID Name])
        s.add_row([1, "Apple"])
        s.add_row([2, "Banana"])
      end
    end

    captured_reader = nil
    Oxcel.open_bytes(bytes) do |reader|
      captured_reader = reader
      refute reader.closed?
      assert_includes reader.inspect, 'sheets=["Items"]'

      # Enumerable support via `each`
      first_two = reader.first(2)
      assert_equal [["ID", "Name"], [1.0, "Apple"]], first_two
    end

    assert captured_reader.closed?
    assert_includes captured_reader.inspect, "(closed)"
    # Idempotent close
    assert_nil captured_reader.close

    # Reading after close raises Oxcel::ClosedWorkbookError
    assert_raises(Oxcel::ClosedWorkbookError) do
      captured_reader.read
    end
  end

  def test_workbook_closed_and_sheet_column_width_and_inspect
    wb = Oxcel::Workbook.new(constant_memory: true)
    refute wb.closed?
    assert_includes wb.inspect, "constant_memory=true"

    sheet = wb.add_sheet("Sales")
    sheet.column_width(2, 28)
    sheet.add_row(["A", "B", "Long column"])
    assert_includes sheet.inspect, 'name="Sales" rows=1'

    bytes = wb.to_bytes
    assert bytes.start_with?("PK")
    assert wb.closed?
    assert_includes wb.inspect, "(closed)"
  end

  def test_a1_coordinate_helpers
    assert_equal "A", Oxcel::A1.col_to_letters(0)
    assert_equal "Z", Oxcel::A1.col_to_letters(25)
    assert_equal "AA", Oxcel::A1.col_to_letters(26)
    assert_equal "XFD", Oxcel::A1.col_to_letters(16_383)

    assert_equal 0, Oxcel::A1.letters_to_col("A")
    assert_equal 27, Oxcel::A1.letters_to_col("ab")
    assert_equal "AB4", Oxcel::A1.format_cell(3, 27)
    assert_equal [2, 1], Oxcel::A1.parse_cell("$B$3")
    assert_equal [0, 0, 9, 3], Oxcel::A1.parse_range("A1:D10")
    assert_equal [1, 2, 1, 2], Oxcel::A1.parse_range("C2")

    assert_raises(ArgumentError) { Oxcel::A1.col_to_letters(-1) }
    assert_raises(ArgumentError) { Oxcel::A1.parse_cell("A0") }
    assert_raises(ArgumentError) { Oxcel::A1.parse_cell("invalid") }
  end

  def test_value_objects_equality_hash_and_inspect
    f1 = Oxcel.formula("=SUM(A1:A5)")
    f2 = Oxcel.formula("=SUM(A1:A5)")
    assert_equal f1, f2
    assert f1.eql?(f2)
    assert_equal f1.hash, f2.hash
    assert_includes f1.inspect, "=SUM(A1:A5)"

    l1 = Oxcel.link("https://example.com", "Docs")
    l2 = Oxcel.link("https://example.com", "Docs")
    assert_equal l1, l2
    assert_equal l1.hash, l2.hash
    assert_includes l1.inspect, "https://example.com"

    wb = Oxcel::Workbook.new
    s1 = wb.add_style(bold: true)
    s2 = wb.add_style(bold: true)
    assert_equal s1, s2
    assert_equal s1.hash, s2.hash
    assert_includes s1.inspect, "Oxcel::Style id="

    c1 = Oxcel.cell(100, style: s1)
    c2 = Oxcel.cell(100, style: s2)
    assert_equal c1, c2
    assert_equal c1.hash, c2.hash
    assert_includes c1.inspect, "value=100"
  end

  def test_resource_columns_shorthand_after_write_and_save_alias
    base_cls = Class.new do
      include Oxcel::Exporter

      sheet_name "Items"
      columns :id, :name, :price

      after_write do |sheet|
        sheet.add_row(["Total", nil, Oxcel.formula("=SUM(C2:C#{sheet.row_count})")])
      end
    end

    child_cls = Class.new(base_cls) do
      sheet_name "ChildItems"
      after_write do |sheet, params|
        sheet.add_row(["Note", params[:note], nil]) if params[:note]
      end
    end

    records = [
      { id: 1, name: "Coffee", price: 500 },
      { id: 2, name: "Tea", price: 400 }
    ]

    Tempfile.create(["resource_save", ".xlsx"]) do |tmp|
      exporter = child_cls.new(records, params: { note: "Reviewed" })
      assert_includes exporter.inspect, 'sheet="ChildItems" columns=3'
      exporter.save(tmp.path)

      Oxcel.open(tmp.path) do |reader|
        assert_equal ["ChildItems"], reader.sheet_names
        rows = reader.read("ChildItems", coerce_integers: true)
        assert_equal %w[id name price], rows[0]
        assert_equal [1, "Coffee", 500], rows[1]
        assert_equal [2, "Tea", 400], rows[2]
        assert_equal "Total", rows[3][0]
        assert_equal ["Note", "Reviewed", nil], rows[4]
        assert_equal({ [3, 2] => "SUM(C2:C3)" }, reader.formulas("ChildItems"))
      end
    end

    # Parent class was not polluted by child's after_write hook
    parent_rows = Oxcel.read(StringIO.new(base_cls.new(records).to_bytes), coerce_integers: true)
    assert_equal 4, parent_rows.size
  end

  def test_native_classes_are_private_constants
    assert_raises(NameError) { Oxcel::NativeReader }
    assert_raises(NameError) { Oxcel::NativeWriter }
  end
end
