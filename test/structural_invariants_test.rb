# frozen_string_literal: true

require "minitest/autorun"
require "bigdecimal"
require "date"
require "stringio"
require "oxcel"
require_relative "support/ooxml_oracle"

class StructuralInvariantsTest < Minitest::Test
  include OoxmlOracle::Assertions

  def test_random_schema_self_consistency_and_error_workbook_non_drop_fuzz
    rng = Random.new(0x0FCE1_610)
    signed_codes = %w[-1 +2 -3.5 +0.25 0 A-10]

    24.times do |trial|
      esc = trial.even?
      strict_mode = (trial % 3 == 0)
      hrow = [1, 2, :auto][trial % 3]

      schema_cls = Class.new do
        include Oxcel::Schema

        escape_formulas esc
        header_row hrow
        sheet_name "Fuzz#{trial}"

        column :code, header: "コード", type: :string, required: true, in: signed_codes
        column :net, header: "金額", type: :integer, required: true, min: -1000, max: 100_000
        column :gross, header: "金額（税込）", type: :integer, required: true, min: -1000, max: 110_000
        column :rate, header: "利率", type: :decimal
        column :due, header: "期日", type: :date
        column :flag, header: "有効", type: :boolean, required: true
      end

      row_count = 3 + rng.rand(5)
      samples = Array.new(row_count) do
        net = rng.rand(-500..50_000)
        {
          code: signed_codes[rng.rand(signed_codes.size)],
          net: net,
          gross: (net * 11) / 10,
          rate: BigDecimal(format("%.2f", rng.rand(-9.99..9.99))),
          due: Date.new(2020 + rng.rand(10), 1 + rng.rand(12), 1 + rng.rand(28)),
          flag: rng.rand(2) == 0
        }
      end

      bytes = schema_cls.template_bytes(sample_rows: samples)
      assert_valid_xlsx(bytes, "fuzz schema trial=#{trial}")

      res = schema_cls.import_bytes(bytes, strict: strict_mode)
      assert res.valid?, "trial=#{trial} esc=#{esc} strict=#{strict_mode} hrow=#{hrow} errors=#{res.errors.map(&:to_s)}"
      assert_equal samples, res.rows, "trial=#{trial} roundtrip mismatch"

      streamed = []
      schema_cls.each_valid_row_bytes(bytes, strict: strict_mode) { |r, _| streamed << r }
      assert_equal res.rows, streamed

      corrupted_rows = [["コード", "金額", "金額（税込）", "利率", "期日", "有効"]]
      samples.each_with_index do |s, idx|
        corrupted_rows << [
          idx.even? ? "INVALID_CODE" : s[:code],
          idx % 3 == 0 ? "not_int" : s[:net],
          s[:gross],
          s[:rate].to_s("F"),
          s[:due],
          s[:flag]
        ]
      end
      corrupted_bytes = Oxcel.to_bytes do |wb|
        wb.add_sheet("Fuzz#{trial}") { |sh| corrupted_rows.each { |r| sh.add_row(r) } }
      end

      [0, 1, nil].each do |limit|
        bad_res = schema_cls.import_bytes(corrupted_bytes, max_errors: limit)
        assert bad_res.invalid?, "trial=#{trial} limit=#{limit} should be invalid"
        err_wb = bad_res.error_workbook
        assert_valid_xlsx(err_wb, "fuzz error_workbook trial=#{trial} limit=#{limit}")
        preserved = Oxcel.read(StringIO.new(err_wb), sheet: "Fuzz#{trial}")
        assert_equal corrupted_rows.size, preserved.size, "trial=#{trial} limit=#{limit} dropped rows!"
      end

      missing_hdr_rows = corrupted_rows.map { |r| [r[0], r[1]] }
      missing_bytes = Oxcel.to_bytes do |wb|
        wb.add_sheet("Fuzz#{trial}") { |sh| missing_hdr_rows.each { |r| sh.add_row(r) } }
      end
      missing_res = schema_cls.import_bytes(missing_bytes)
      assert missing_res.invalid?
      missing_err_wb = missing_res.error_workbook
      assert_equal missing_hdr_rows.size, Oxcel.read(StringIO.new(missing_err_wb), sheet: "Fuzz#{trial}").size
    end
  end

  def test_value_type_roundtrip_contract_across_paths
    rng = Random.new(0x71DE_0D07)
    tod_values = [
      Oxcel::TimeOfDay.new(0, 0, 0, 0),
      Oxcel::TimeOfDay.new(0, 0, 0, 1),
      Oxcel::TimeOfDay.new(12, 0, 0, 123_456),
      Oxcel::TimeOfDay.new(23, 59, 59, 999_999)
    ] + Array.new(25) do
      Oxcel::TimeOfDay.new(rng.rand(24), rng.rand(60), rng.rand(60), rng.rand(1_000_000))
    end

    dur_values = [
      Oxcel::Duration.new(hours: 0),
      Oxcel::Duration.new(hours: 26, min: 15, sec: 30, usec: 500_000),
      Oxcel::Duration.new(hours: 100, min: 0, sec: 1)
    ]

    date_values = [Date.new(1900, 3, 1), Date.new(2000, 2, 29), Date.new(2026, 12, 31)]
    time_values = [Time.utc(2026, 1, 1, 0, 0, 1), Time.utc(2026, 6, 15, 14, 30, 45)]

    all_values = tod_values + dur_values + date_values + time_values

    [false, true].each do |cm|
      bytes = Oxcel.to_bytes(constant_memory: cm) do |wb|
        wb.add_sheet("Types") do |s|
          all_values.each_with_index { |v, idx| s.add_row([idx, v]) }
        end
      end
      assert_valid_xlsx(bytes, "value types cm=#{cm}")

      read_vals = Oxcel.read(StringIO.new(bytes), sheet: "Types").map { |r| r[1] }
      stream_vals = []
      csv_out = StringIO.new
      Oxcel.open_bytes(bytes) do |reader|
        reader.each_row("Types") { |r| stream_vals << r[1] }
        reader.to_csv("Types", io: csv_out)
      end

      assert_equal all_values, read_vals, "cm=#{cm} read mismatch"
      assert_equal all_values, stream_vals, "cm=#{cm} each_row mismatch"
      assert_equal all_values.size, csv_out.string.lines.size
    end
  end

  def test_write_policy_pairwise_matrix_across_all_entrypoints
    big_int = (1 << 53) + 9
    overlong = "a" * 32_768
    formula = "=SUM(A1:A2)"

    cases = [
      { escape_formulas: false, large_integers: :float, on_truncate: :truncate, strict: false },
      { escape_formulas: true,  large_integers: :string, on_truncate: :truncate, strict: false },
      { escape_formulas: true,  large_integers: :raise,  on_truncate: :truncate, strict: false },
      { escape_formulas: false, large_integers: :float,  on_truncate: :raise,    strict: false },
      { escape_formulas: true,  large_integers: nil,     on_truncate: nil,       strict: true },
      { escape_formulas: false, large_integers: :string, on_truncate: nil,       strict: true }
    ]

    cases.each do |opts|
      [
        [:big_int, big_int],
        [:overlong, overlong],
        [:formula, formula],
        [:signed_str, "-1"]
      ].each do |label, val|
        outcomes = {}

        outcomes[:workbook] = capture_write_outcome do
          Oxcel.to_bytes(**opts) do |wb|
            wb.add_sheet("Data") { |s| s.add_row([val]) }
          end
        end

        exp_cls = Class.new do
          include Oxcel::Exporter

          sheet_name "Data"
          include_header false
          column :v
        end

        outcomes[:exporter_to_bytes] = capture_write_outcome do
          exp_cls.new([{ v: val }], **opts).to_bytes
        end

        outcomes[:exporter_write_to] = capture_write_outcome do
          Oxcel.to_bytes do |wb|
            exp_cls.new([{ v: val }], **opts).write_to(wb)
          end
        end

        tmpl = Oxcel.to_bytes(constant_memory: false) do |wb|
          wb.add_sheet("Data") { |s| s.add_row(["{{v}}"]) }
        end
        outcomes[:template] = capture_write_outcome do
          Oxcel::Template.render_bytes(tmpl, { v: val }, **opts)
        end

        baseline = outcomes[:workbook]
        outcomes.each do |api, actual|
          assert_equal baseline, actual, "Policy divergence on #{api} vs :workbook for #{label} opts=#{opts.inspect}"
        end
      end
    end
  end

  private

  def capture_write_outcome
    bytes = yield
    [:ok, Oxcel.read(StringIO.new(bytes), sheet: "Data", coerce_integers: true)]
  rescue Oxcel::DataLossError
    [:data_loss_error]
  end
end
