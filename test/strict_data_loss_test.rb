# frozen_string_literal: true

require "minitest/autorun"
require "tempfile"
require "oxcel"

class StrictDataLossTest < Minitest::Test
  MAX_SAFE = 1 << 53

  def teardown
    Oxcel.reset_config!
  end

  def test_large_integers_policies_on_writer_and_template
    safe_pos = MAX_SAFE
    safe_neg = -MAX_SAFE
    large_pos = MAX_SAFE + 1
    large_neg = -(MAX_SAFE + 1)
    bignum = 10**30 + 7

    [false, true].each do |cm|
      bytes_str = Oxcel.to_bytes(constant_memory: cm, escape_formulas: true, large_integers: :string) do |wb|
        wb.add_sheet("Data") do |s|
          s.add_row([safe_pos, safe_neg, large_pos, large_neg, bignum])
        end
      end
      row = Oxcel.open_bytes(bytes_str) { |r| r.read("Data", coerce_integers: true).first }
      assert_equal [safe_pos, safe_neg, large_pos.to_s, large_neg.to_s, bignum.to_s], row

      err = assert_raises(Oxcel::DataLossError) do
        Oxcel.to_bytes(constant_memory: cm, large_integers: :raise) do |wb|
          wb.add_sheet("Data") { |s| s.add_row([large_pos]) }
        end
      end
      assert_kind_of Oxcel::Error, err
      assert_match(/2\^53/, err.message)

      assert_raises(Oxcel::DataLossError) do
        Oxcel.to_bytes(constant_memory: cm, large_integers: :raise) do |wb|
          wb.add_sheet("Data") { |s| s.add_row([bignum]) }
        end
      end

      bytes_safe = Oxcel.to_bytes(constant_memory: cm, large_integers: :raise) do |wb|
        wb.add_sheet("Data") { |s| s.add_row([safe_pos, safe_neg]) }
      end
      assert_equal [safe_pos, safe_neg], Oxcel.open_bytes(bytes_safe) { |r| r.read("Data", coerce_integers: true).first }
    end

    template = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("T") { |s| s.add_row(["{{a}}", "{{b}}", "{{c}}", "{{d}}"]) }
    end
    rendered = Oxcel::Template.render_bytes(
      template,
      { a: safe_pos, b: large_pos, c: large_neg, d: bignum },
      escape_formulas: true,
      large_integers: :string
    )
    t_row = Oxcel.open_bytes(rendered) { |r| r.read("T", coerce_integers: true).first }
    assert_equal [safe_pos, large_pos.to_s, large_neg.to_s, bignum.to_s], t_row

    assert_raises(Oxcel::DataLossError) do
      Oxcel::Template.render_bytes(template, { a: large_pos }, large_integers: :raise)
    end
    assert_raises(Oxcel::DataLossError) do
      Oxcel::Template.render_bytes(template, { a: bignum }, large_integers: :raise)
    end
  end

  def test_on_truncate_policies_on_writer_rich_text_merge_and_template
    exact_limit = "a" * 32_767
    over_ascii = "a" * 32_768
    over_emoji = "😀" * 16_384

    [false, true].each do |cm|
      ok_bytes = Oxcel.to_bytes(constant_memory: cm, on_truncate: :raise) do |wb|
        wb.add_sheet("Data") { |s| s.add_row([exact_limit]) }
      end
      assert_equal exact_limit, Oxcel.open_bytes(ok_bytes) { |r| r.read("Data").first.first }

      assert_raises(Oxcel::DataLossError) do
        Oxcel.to_bytes(constant_memory: cm, on_truncate: :raise) do |wb|
          wb.add_sheet("Data") { |s| s.add_row([over_ascii]) }
        end
      end

      assert_raises(Oxcel::DataLossError) do
        Oxcel.to_bytes(constant_memory: cm, on_truncate: :raise) do |wb|
          wb.add_sheet("Data") { |s| s.add_row([over_emoji]) }
        end
      end

      _out, err_io = capture_io do
        warn_bytes = Oxcel.to_bytes(constant_memory: cm, on_truncate: :warn) do |wb|
          wb.add_sheet("Data") { |s| s.add_row([over_emoji]) }
        end
        got = Oxcel.open_bytes(warn_bytes) { |r| r.read("Data").first.first }
        assert_equal "😀" * 16_383, got
      end
      assert_match(/truncated/i, err_io)
    end

    assert_raises(Oxcel::DataLossError) do
      Oxcel.to_bytes(constant_memory: false, on_truncate: :raise) do |wb|
        bold = wb.add_style(bold: true)
        wb.add_sheet("Data") do |s|
          s.add_row([Oxcel.rich_text([["a" * 20_000, bold], ["b" * 13_000, nil]])])
        end
      end
    end

    assert_raises(Oxcel::DataLossError) do
      Oxcel.to_bytes(constant_memory: false, on_truncate: :raise) do |wb|
        wb.add_sheet("Data") { |s| s.merge_range(0, 0, 0, 1, over_ascii) }
      end
    end

    template = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("T") { |s| s.add_row(["{{val}}"]) }
    end
    assert_raises(Oxcel::DataLossError) do
      Oxcel::Template.render_bytes(template, { val: over_ascii }, on_truncate: :raise)
    end
    _out, t_err = capture_io do
      rendered = Oxcel::Template.render_bytes(template, { val: over_emoji }, on_truncate: :warn)
      got = Oxcel.open_bytes(rendered) { |r| r.read("T").first.first }
      assert_equal "😀" * 16_383, got
    end
    assert_match(/truncated/i, t_err)
  end

  def test_strict_bundle_on_write_and_exporter
    assert_raises(Oxcel::DataLossError) do
      Oxcel.to_bytes(strict: true) do |wb|
        wb.add_sheet("Data") { |s| s.add_row([MAX_SAFE + 1]) }
      end
    end

    assert_raises(Oxcel::DataLossError) do
      Oxcel.to_bytes(strict: true) do |wb|
        wb.add_sheet("Data") { |s| s.add_row(["a" * 32_768]) }
      end
    end

    bytes = Oxcel.to_bytes(strict: true, large_integers: :string) do |wb|
      wb.add_sheet("Data") { |s| s.add_row([MAX_SAFE + 1]) }
    end
    assert_equal [(MAX_SAFE + 1).to_s], Oxcel.open_bytes(bytes) { |r| r.read("Data").first }

    exporter_class = Class.new do
      include Oxcel::Exporter

      sheet_name "Orders"
      strict true
      column :id, header: "ID"
    end
    item = Struct.new(:id).new(MAX_SAFE + 1)
    assert_raises(Oxcel::DataLossError) { exporter_class.new([item]).to_bytes }

    safe_bytes = exporter_class.new([item], large_integers: :string).to_bytes
    rows = Oxcel.open_bytes(safe_bytes) { |r| r.read("Orders") }
    assert_equal [["ID"], [(MAX_SAFE + 1).to_s]], rows
  end

  def test_duplicate_headers_on_each_hash
    bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Data") do |s|
        s.add_row(%w[id name name])
        s.add_row([1, "Alice", "Bob"])
      end
    end

    default_rows = Oxcel.open_bytes(bytes) { |r| r.each_hash("Data").to_a }
    assert_equal [{ "id" => 1.0, "name" => "Bob" }], default_rows

    assert_raises(Oxcel::DuplicateHeaderError) do
      Oxcel.open_bytes(bytes) { |r| r.each_hash("Data", duplicate_headers: :raise).to_a }
    end

    assert_raises(Oxcel::DuplicateHeaderError) do
      Oxcel.open_bytes(bytes) { |r| r.each_hash("Data", strict: true).to_a }
    end

    assert_raises(Oxcel::DuplicateHeaderError) do
      Oxcel.open_bytes(bytes) { |r| r.each_hash("Data", headers: %w[a b a], duplicate_headers: :raise).to_a }
    end
  end

  def test_schema_import_bytes_each_valid_row_bytes_strict_sheet_and_duplicate_headers
    schema_class = Class.new do
      include Oxcel::Schema

      sheet_name "Orders"
      column :id, header: "ID", type: :integer, required: true
      column :name, header: "Name", aliases: ["氏名"], type: :string, required: true
    end

    good_bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Orders") do |s|
        s.add_row(%w[ID Name])
        s.add_row([1, "Alice"])
        s.add_row(["bad", "Bob"])
        s.add_row([3, "Carol"])
      end
    end

    res = schema_class.import_bytes(good_bytes, strict: true)
    refute res.valid?
    assert_equal 3, res.total_rows
    assert_equal [{ id: 1, name: "Alice" }, { id: 3, name: "Carol" }], res.rows
    assert_equal 1, res.errors.size

    yielded = []
    err_lines = []
    schema_class.each_valid_row_bytes(
      good_bytes,
      strict: true,
      on_error: ->(_errs, line) { err_lines << line }
    ) do |row, line|
      yielded << [row, line]
    end
    assert_equal [[{ id: 1, name: "Alice" }, 2], [{ id: 3, name: "Carol" }, 4]], yielded
    assert_equal [3], err_lines

    enum = schema_class.each_valid_row_bytes(good_bytes)
    assert_kind_of Enumerator, enum
    assert_equal 2, enum.to_a.size

    assert_raises(TypeError) { schema_class.import_bytes(123) }

    wrong_sheet_bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Sheet1") do |s|
        s.add_row(%w[ID Name])
        s.add_row([1, "Alice"])
      end
    end

    fallback_res = schema_class.import_bytes(wrong_sheet_bytes)
    assert fallback_res.valid?
    assert_equal [{ id: 1, name: "Alice" }], fallback_res.rows

    assert_raises(Oxcel::Error) do
      schema_class.import_bytes(wrong_sheet_bytes, strict_sheet: true)
    end
    assert_raises(Oxcel::Error) do
      schema_class.import_bytes(wrong_sheet_bytes, strict: true)
    end

    dup_header_bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Orders") do |s|
        s.add_row(["ID", "Name", "氏名"])
        s.add_row([1, "Alice", "アリス"])
      end
    end
    assert_raises(Oxcel::DuplicateHeaderError) do
      schema_class.import_bytes(dup_header_bytes, duplicate_headers: :raise)
    end
    assert_raises(Oxcel::DuplicateHeaderError) do
      schema_class.import_bytes(dup_header_bytes, strict: true)
    end
  end

  def test_configuration_defaults_and_validation
    Oxcel.configure do |cfg|
      cfg.large_integers = :string
      cfg.on_truncate = :raise
      cfg.duplicate_headers = :raise
      cfg.strict_sheet = true
    end

    assert_equal :string, Oxcel.config.large_integers
    assert_equal :raise, Oxcel.config.on_truncate
    assert_equal :raise, Oxcel.config.duplicate_headers
    assert_equal true, Oxcel.config.strict_sheet

    assert_raises(ArgumentError) { Oxcel.config.large_integers = :bogus }
    assert_raises(ArgumentError) { Oxcel.config.on_truncate = :bogus }
    assert_raises(ArgumentError) { Oxcel.config.duplicate_headers = :bogus }
  end
end
