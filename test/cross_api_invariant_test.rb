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
