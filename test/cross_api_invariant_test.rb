# frozen_string_literal: true

require "minitest/autorun"
require "bigdecimal"
require "date"
require "stringio"
require "oxcel"
require_relative "support/adversarial_values"
require_relative "support/ooxml_oracle"

class CrossApiInvariantTest < Minitest::Test
  include OoxmlOracle::Assertions

  def test_writer_and_template_equivalence_across_adversarial_values
    values = AdversarialValues.all_scalar_values
    rng = Random.new(0xA11_CE55)
    25.times { values = values + [AdversarialValues.random_string(rng)] }

    [true, false].each do |escape_formulas|
      template_bytes = Oxcel.to_bytes(constant_memory: false, escape_formulas: false) do |wb|
        wb.add_sheet("Data") do |s|
          values.each_index do |idx|
            s.add_row([idx, "{{v_#{idx}}}"])
          end
        end
      end

      data = {}
      values.each_with_index { |val, idx| data["v_#{idx}"] = val }

      rendered_bytes = Oxcel::Template.render_bytes(
        template_bytes,
        data,
        escape_formulas: escape_formulas
      )
      assert_valid_xlsx(rendered_bytes, "template escape_formulas=#{escape_formulas}")
      template_rows = read_single_col(rendered_bytes)

      [false, true].each do |constant_memory|
        written_bytes = Oxcel.to_bytes(
          constant_memory: constant_memory,
          escape_formulas: escape_formulas
        ) do |wb|
          wb.add_sheet("Data") do |s|
            values.each_with_index { |val, idx| s.add_row([idx, val]) }
          end
        end
        assert_valid_xlsx(written_bytes, "writer cm=#{constant_memory} escape_formulas=#{escape_formulas}")
        writer_rows = read_single_col(written_bytes)

        values.each_with_index do |val, idx|
          expected = normalize_cell(writer_rows[idx])
          actual = normalize_cell(template_rows[idx])
          msg = "Writer(cm=#{constant_memory}) vs Template mismatch for val=#{val.inspect} (idx=#{idx}, escape_formulas=#{escape_formulas})"
          if expected.nil?
            assert_nil actual, msg
          else
            assert_equal expected, actual, msg
          end
        end
      end
    end
  end

  def test_schema_roundtrip_all_seven_types_and_constraints
    [true, false].each do |esc|
      schema_cls = Class.new do
        include Oxcel::Schema

        escape_formulas esc
        sheet_name "AllTypes"

        column :code, header: "Code", type: :string, required: true, pattern: /\A[A-Z]{2}-\d{3}\z/
        column :qty, header: "Qty", type: :integer, required: true, in: %w[-1 +2 10], min: -10, max: 100
        column :ratio, header: "Ratio", type: :float, min: -5.5, max: 5.5
        column :price, header: "Price", type: :decimal, min: BigDecimal("-100.5"), max: BigDecimal("9999.99")
        column :due, header: "Due", type: :date, min: Date.new(2020, 1, 1), max: Date.new(2030, 12, 31)
        column :logged_at, header: "LoggedAt", type: :datetime, min: Time.utc(2020, 1, 1), max: Time.utc(2030, 12, 31)
        column :active, header: "Active", type: :boolean, required: true, in: %w[はい いいえ]
        column :note, header: "Note", type: :string, default: "N/A"
      end

      samples = [
        {
          code: "AB-001",
          qty: -1,
          ratio: -2.25,
          price: BigDecimal("123.45"),
          due: Date.new(2026, 4, 1),
          logged_at: Time.utc(2026, 4, 1, 9, 30, 0),
          active: true,
          note: nil
        },
        {
          code: "CD-999",
          qty: 2,
          ratio: 3.5,
          price: BigDecimal("-50.25"),
          due: Date.new(2026, 12, 25),
          logged_at: Time.utc(2026, 12, 25, 18, 0, 0),
          active: false,
          note: "memo"
        }
      ]

      bytes = schema_cls.template_bytes(sample_rows: samples)
      assert_valid_xlsx(bytes, "schema all_types esc=#{esc}")

      result = schema_cls.import(StringIO.new(bytes))
      assert result.valid?, "Expected valid roundtrip (esc=#{esc}), got errors: #{result.errors.map(&:to_s)}"
      assert_equal 2, result.rows.size

      assert_equal "AB-001", result.rows[0][:code]
      assert_equal(-1, result.rows[0][:qty])
      assert_in_delta(-2.25, result.rows[0][:ratio], 1e-9)
      assert_equal BigDecimal("123.45"), result.rows[0][:price]
      assert_equal Date.new(2026, 4, 1), result.rows[0][:due]
      assert_equal Time.utc(2026, 4, 1, 9, 30, 0), result.rows[0][:logged_at]
      assert_equal true, result.rows[0][:active]
      assert_equal "N/A", result.rows[0][:note]

      assert_equal "CD-999", result.rows[1][:code]
      assert_equal 2, result.rows[1][:qty]
      assert_equal false, result.rows[1][:active]
      assert_equal "memo", result.rows[1][:note]

      streamed = []
      schema_cls.each_valid_row(StringIO.new(bytes)) { |row, _line| streamed << row }
      assert_equal result.rows, streamed
    end
  end

  def test_schema_roundtrip_string_negative_and_plus_in_values
    schema_cls = Class.new do
      include Oxcel::Schema

      escape_formulas true
      column :delta, header: "Delta", type: :integer, in: %w[-1 +2]
      column :flag, header: "Flag", type: :boolean, in: %w[はい いいえ]
    end

    bytes = schema_cls.template_bytes(sample_rows: [
      { delta: "-1", flag: "はい" },
      { delta: "+2", flag: "いいえ" }
    ])
    assert_valid_xlsx(bytes, "schema signed in_values")

    result = schema_cls.import(StringIO.new(bytes))
    assert result.valid?, "Expected valid roundtrip, got errors: #{result.errors.map(&:to_s)}"
    assert_equal [{ delta: -1, flag: true }, { delta: 2, flag: false }], result.rows
  end

  def test_schema_rejects_invalid_in_values_at_definition_time
    assert_raises(ArgumentError) do
      Class.new do
        include Oxcel::Schema

        column :age, type: :integer, in: ["abc"]
      end
    end

    assert_raises(ArgumentError) do
      Class.new do
        include Oxcel::Schema

        column :flag, type: :boolean, in: ["maybe"]
      end
    end

    assert_raises(ArgumentError) do
      Class.new do
        include Oxcel::Schema

        column :due, type: :date, in: ["not-a-date"]
      end
    end
  end

  def test_schema_auto_header_row_prefers_required_and_exact_matches
    schema_cls = Class.new do
      include Oxcel::Schema

      header_row :auto
      column :sku, header: "SKU", type: :string, required: true
      column :note, header: "備考", aliases: ["メモ"], type: :string, required: false
    end

    bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Sheet1") do |s|
        s.add_row(["メモ（記入例）", "タイトル"])
        s.add_row(["SKU", "備考"])
        s.add_row(["ITEM-001", "テスト"])
      end
    end

    result = schema_cls.import(StringIO.new(bytes))
    assert result.valid?, "Expected auto header to pick row 2, got errors: #{result.errors.map(&:to_s)}"
    assert_equal 2, result.header_row_number
    assert_equal [{ sku: "ITEM-001", note: "テスト" }], result.rows

    tie_bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Sheet1") do |s|
        s.add_row(["メモ（注記）"])
        s.add_row(["SKU"])
        s.add_row(["ITEM-002"])
      end
    end

    tie_result = schema_cls.import(StringIO.new(tie_bytes))
    assert tie_result.valid?, "Expected auto header tie-break to prefer required exact header on row 2, got errors: #{tie_result.errors.map(&:to_s)}"
    assert_equal 2, tie_result.header_row_number
    assert_equal [{ sku: "ITEM-002", note: nil }], tie_result.rows
  end

  def test_exporter_to_bytes_and_write_to_enforce_identical_policies
    big_int = (1 << 53) + 7
    long_str = "x" * 32_800
    formula_str = "=SUM(A1:A2)"

    strict_cls = Class.new do
      include Oxcel::Exporter

      sheet_name "Strict"
      strict true
      escape_formulas true
      column :val
    end

    assert_raises(Oxcel::DataLossError) { strict_cls.new([{ val: big_int }]).to_bytes }
    assert_raises(Oxcel::DataLossError) do
      Oxcel.to_bytes { |wb| strict_cls.new([{ val: big_int }]).write_to(wb) }
    end

    assert_raises(Oxcel::DataLossError) { strict_cls.new([{ val: long_str }]).to_bytes }
    assert_raises(Oxcel::DataLossError) do
      Oxcel.to_bytes { |wb| strict_cls.new([{ val: long_str }]).write_to(wb) }
    end

    mixed_cls = Class.new do
      include Oxcel::Exporter

      sheet_name "Mixed"
      strict true
      large_integers :string
      escape_formulas true
      column :val
    end

    rows = [{ val: big_int }, { val: formula_str }]
    direct_bytes = mixed_cls.new(rows).to_bytes
    write_to_bytes = Oxcel.to_bytes { |wb| mixed_cls.new(rows).write_to(wb) }

    assert_equal Oxcel.read(StringIO.new(direct_bytes)), Oxcel.read(StringIO.new(write_to_bytes))
    assert_equal [["val"], [big_int.to_s], ["'=SUM(A1:A2)"]], Oxcel.read(StringIO.new(write_to_bytes))

    assert_raises(Oxcel::DataLossError) { mixed_cls.new([{ val: long_str }]).to_bytes }
    assert_raises(Oxcel::DataLossError) do
      Oxcel.to_bytes { |wb| mixed_cls.new([{ val: long_str }]).write_to(wb) }
    end

    restored_bytes = Oxcel.to_bytes(constant_memory: false) do |wb|
      strict_cls.new([{ val: "ok" }]).write_to(wb)
      wb.add_sheet("After") do |s|
        s.add_row([big_int, long_str, formula_str])
      end
    end
    after_rows = Oxcel.read(StringIO.new(restored_bytes), sheet: "After")
    assert_equal formula_str, after_rows[0][2]
    assert_equal 32_767, after_rows[0][1].length
  end

  def test_time_of_day_microsecond_roundtrip_invariant
    samples = [
      Oxcel::TimeOfDay.new(0, 0, 0, 0),
      Oxcel::TimeOfDay.new(0, 0, 0, 1),
      Oxcel::TimeOfDay.new(9, 30, 15, 500_000),
      Oxcel::TimeOfDay.new(12, 0, 0, 123_456),
      Oxcel::TimeOfDay.new(23, 59, 59, 999_000),
      Oxcel::TimeOfDay.new(23, 59, 59, 999_999)
    ]

    [false, true].each do |cm|
      bytes = Oxcel.to_bytes(constant_memory: cm) do |wb|
        wb.add_sheet("Times") do |s|
          samples.each { |tod| s.add_row([tod]) }
        end
      end
      assert_valid_xlsx(bytes, "time_of_day cm=#{cm}")

      read_rows = Oxcel.read(StringIO.new(bytes), sheet: "Times").map(&:first)
      stream_rows = []
      Oxcel.open_bytes(bytes) do |r|
        r.each_row("Times") { |row| stream_rows << row.first }
      end

      [read_rows, stream_rows].each do |actual_list|
        assert_equal samples.size, actual_list.size
        samples.zip(actual_list).each do |expected, actual|
          assert_instance_of Oxcel::TimeOfDay, actual, "cm=#{cm} expected TimeOfDay for #{expected}"
          assert_equal expected, actual, "cm=#{cm} microsecond mismatch for #{expected}"
        end
      end
    end
  end

  def test_error_workbook_never_drops_source_rows_invariant
    schema_cls = Class.new do
      include Oxcel::Schema

      column :code, header: "Code", type: :string, required: true
      column :qty, header: "Qty", type: :integer, required: true
    end

    missing_header_rows = [
      ["Code"],
      ["A-1"],
      ["A-2"],
      ["A-3"]
    ]
    missing_bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Orders") { |s| missing_header_rows.each { |r| s.add_row(r) } }
    end
    missing_res = schema_cls.import(StringIO.new(missing_bytes))
    assert missing_res.invalid?
    assert_equal [:missing_header], missing_res.errors.map(&:code)
    missing_err_wb = missing_res.error_workbook
    assert_equal missing_header_rows, Oxcel.read(StringIO.new(missing_err_wb), sheet: "Orders")

    unmatched_rows = [
      ["Foo", "Bar"],
      ["x", "y"],
      ["p", "q"]
    ]
    unmatched_bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Unmatched") { |s| unmatched_rows.each { |r| s.add_row(r) } }
    end
    unmatched_res = schema_cls.import(StringIO.new(unmatched_bytes))
    assert unmatched_res.invalid?
    unmatched_err_wb = unmatched_res.error_workbook
    assert_equal unmatched_rows, Oxcel.read(StringIO.new(unmatched_err_wb), sheet: "Unmatched")

    mixed_rows = [
      ["Code", "Qty"],
      ["A-1", "bad1"],
      ["A-2", "bad2"],
      ["A-3", 10],
      ["A-4", "bad3"],
      ["A-5", 20]
    ]
    mixed_bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Batch") { |s| mixed_rows.each { |r| s.add_row(r) } }
    end

    [0, 1].each do |limit|
      trunc_res = schema_cls.import(StringIO.new(mixed_bytes), max_errors: limit)
      assert trunc_res.invalid?
      assert trunc_res.truncated?
      assert_equal limit, trunc_res.error_count
      trunc_err_wb = trunc_res.error_workbook
      assert_equal mixed_rows, Oxcel.read(StringIO.new(trunc_err_wb), sheet: "Batch")
    end
  end

  def test_duplicate_headers_last_consistency_between_each_hash_and_schema_import
    bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Dup") do |s|
        s.add_row(["Name", "Amount", "Name", "Amount"])
        s.add_row(["first_a", 10, "last_a", 100])
        s.add_row(["first_b", 20, "last_b", 200])
      end
    end

    hash_rows = Oxcel.each_hash(StringIO.new(bytes), sheet: "Dup", duplicate_headers: :last).to_a

    [1, :auto].each do |hrow|
      schema_cls = Class.new do
        include Oxcel::Schema

        header_row hrow
        column :name, header: "Name", type: :string
        column :amount, header: "Amount", type: :integer
      end

      res = schema_cls.import(StringIO.new(bytes), sheet: "Dup", duplicate_headers: :last)
      assert res.valid?, "header_row=#{hrow} errors: #{res.errors.map(&:to_s)}"
      expected = hash_rows.map { |h| { name: h["Name"], amount: h["Amount"] } }
      assert_equal expected, res.rows
      assert_equal [{ name: "last_a", amount: 100 }, { name: "last_b", amount: 200 }], res.rows
    end
  end

  def test_strict_schema_accepts_distinct_exact_headers_with_parenthetical_suffixes
    schema_cls = Class.new do
      include Oxcel::Schema

      column :net, header: "金額", type: :integer, required: true
      column :gross, header: "金額（税込）", type: :integer, required: true
    end

    bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Prices") do |s|
        s.add_row(["金額", "金額（税込）"])
        s.add_row([1000, 1100])
      end
    end

    res = schema_cls.import(StringIO.new(bytes), strict: true)
    assert res.valid?, "Expected distinct exact headers to pass strict mode, got: #{res.errors.map(&:to_s)}"
    assert_equal [{ net: 1000, gross: 1100 }], res.rows

    ambiguous_schema = Class.new do
      include Oxcel::Schema

      column :net, header: "金額", type: :integer, required: true
    end

    ambiguous_bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Prices") do |s|
        s.add_row(["金額", "金額（円）"])
        s.add_row([1000, 2000])
      end
    end

    assert_raises(Oxcel::DuplicateHeaderError) do
      ambiguous_schema.import(StringIO.new(ambiguous_bytes), strict: true)
    end
  end

  def test_duration_constructor_sign_equivalence_invariant
    assert_equal Oxcel::Duration.new(seconds: -1800), Oxcel::Duration.new(min: -30)
    assert_equal Oxcel::Duration.new(hours: 0, min: -30), Oxcel::Duration.new(min: -30)
    assert_equal Oxcel::Duration.new(seconds: -45), Oxcel::Duration.new(sec: -45)
    assert_equal Oxcel::Duration.from_microseconds(-250_000), Oxcel::Duration.new(usec: -250_000)
    assert_equal(
      Oxcel::Duration.from_microseconds(-((5415 * 1_000_000) + 500)),
      Oxcel::Duration.new(hours: -1, min: -30, sec: -15, usec: -500)
    )
    assert Oxcel::Duration.new(min: -30).negative?
    assert_equal "-00:30:00", Oxcel::Duration.new(min: -30).to_s

    assert_raises(ArgumentError) { Oxcel::Duration.new(hours: -1, min: 30) }
    assert_raises(ArgumentError) { Oxcel::Duration.new(min: -1, sec: 1) }
    assert_raises(ArgumentError) { Oxcel::Duration.new(hours: 1, usec: -1) }
  end

  def test_schema_signed_string_in_values_roundtrip_and_formula_safety
    schema_cls = Class.new do
      include Oxcel::Schema

      column :code, header: "Code", type: :string, in: %w[-1 +2 -3.5 +0.25]
    end

    bytes = schema_cls.template_bytes(sample_rows: [
      { code: "-1" },
      { code: "+2" },
      { code: "-3.5" },
      { code: "+0.25" }
    ])
    assert_valid_xlsx(bytes, "schema signed string in values")

    result = schema_cls.import(StringIO.new(bytes))
    assert result.valid?, "Expected valid roundtrip for signed strings, got: #{result.errors.map(&:to_s)}"
    assert_equal(
      [{ code: "-1" }, { code: "+2" }, { code: "-3.5" }, { code: "+0.25" }],
      result.rows
    )

    formula_bytes = Oxcel.to_bytes(escape_formulas: true) do |wb|
      wb.add_sheet("Check") do |s|
        s.add_row(["-1", "+2", "=SUM(A1:A2)", "+cmd|' /C calc'!A0", "-2+3", "@SUM(1,2)"])
      end
    end
    row = Oxcel.read(StringIO.new(formula_bytes), sheet: "Check").first
    assert_equal ["-1", "+2", "'=SUM(A1:A2)", "'+cmd|' /C calc'!A0", "'-2+3", "'@SUM(1,2)"], row
  end

  private

  def read_single_col(bytes)
    rows = []
    Oxcel.open_bytes(bytes) do |r|
      r.each_row("Data", coerce_integers: true, skip_empty: false, preserve_leading_empty: true) do |row|
        rows << row[1]
      end
    end
    rows
  end

  def normalize_cell(val)
    return 0 if val.is_a?(Float) && val == 0.0

    val
  end
end
