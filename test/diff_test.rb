# frozen_string_literal: true

require "minitest/autorun"
require "stringio"
require "tempfile"
require "oxcel"

class DiffTest < Minitest::Test
  def test_identical_workbooks_from_paths_and_ios
    bytes_a = Oxcel.to_bytes(constant_memory: true) do |wb|
      wb.add_sheet("Orders") do |s|
        s.add_row(["ID", "Customer", "Amount"])
        s.add_row([1, "Alice", 1200.5])
        s.add_row([2, "Bob", 3400])
      end
    end

    bytes_b = Oxcel.to_bytes(constant_memory: true) do |wb|
      wb.add_sheet("Orders") do |s|
        s.add_row(["ID", "Customer", "Amount"])
        s.add_row([1, "Alice", 1200.5])
        s.add_row([2, "Bob", 3400])
      end
    end

    res = Oxcel.diff(StringIO.new(bytes_a), StringIO.new(bytes_b))
    assert_instance_of Oxcel::Diff::Result, res
    assert res.identical?
    refute res.different?
    assert res.sheets_match?
    assert res.sheet_types_match?
    assert_empty res.differences
    assert_includes res.summary, "Identical"
  end

  def test_cell_differences_tolerance_trailing_nils_and_truncation
    bytes_a = Oxcel.to_bytes do |wb|
      wb.add_sheet("Data") do |s|
        s.add_row(["Name", "Score", "Note", nil])
        s.add_row(["Alice", 1.0001, "ok"])
        s.add_row(["Bob", 2.0, "same"])
        s.add_row(["Carol", 3.0, "extra"])
      end
    end

    bytes_b = Oxcel.to_bytes do |wb|
      wb.add_sheet("Data") do |s|
        s.add_row(["Name", "Score", "Note"])
        s.add_row(["Alice", 1.0002, "changed"])
        s.add_row(["Bob", 2.0, "same"])
      end
    end

    # With tolerance 0.001, Score matches (1.0001 vs 1.0002), trailing nil ignored;
    # remaining diffs: C2 ("ok" vs "changed") and row 4 (A4, B4, C4).
    res = Oxcel.diff(StringIO.new(bytes_a), StringIO.new(bytes_b), tolerance: 0.001)
    assert res.different?
    refute res.truncated?
    assert_equal %w[C2 A4 B4 C4], res.differences.map(&:cell_ref)
    assert_equal "ok", res.differences.first.left
    assert_equal "changed", res.differences.first.right
    assert_includes res.to_s, "Data!C2"

    # Truncation via max_diffs
    truncated = Oxcel.diff(StringIO.new(bytes_a), StringIO.new(bytes_b), tolerance: 0.001, max_diffs: 2)
    assert truncated.truncated?
    assert_equal 2, truncated.differences.size
    assert_includes truncated.summary, "2+ (truncated)"
  end

  def test_sheet_name_mismatch_and_sheet_filter
    bytes_a = Oxcel.to_bytes do |wb|
      wb.add_sheet("Common") { |s| s.add_row([1, 2]) }
      wb.add_sheet("OnlyA") { |s| s.add_row([3]) }
    end
    bytes_b = Oxcel.to_bytes do |wb|
      wb.add_sheet("Common") { |s| s.add_row([1, 2]) }
      wb.add_sheet("OnlyB") { |s| s.add_row([3]) }
    end

    full = Oxcel.diff(StringIO.new(bytes_a), StringIO.new(bytes_b))
    assert full.different?
    refute full.sheets_match?
    assert full.sheet_types_match?
    assert_empty full.differences

    filtered = Oxcel.diff(StringIO.new(bytes_a), StringIO.new(bytes_b), sheets: ["Common"])
    assert filtered.identical?
  end

  def test_col_to_letters
    assert_equal "A", Oxcel::A1.col_to_letters(0)
    assert_equal "Z", Oxcel::A1.col_to_letters(25)
    assert_equal "AA", Oxcel::A1.col_to_letters(26)
    assert_equal "AB", Oxcel::A1.col_to_letters(27)
    assert_equal "XFD", Oxcel::A1.col_to_letters(16_383)
  end
end
