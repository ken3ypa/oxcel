# frozen_string_literal: true

require "minitest/autorun"
require "bigdecimal"
require "tmpdir"
require "oxcel"
require_relative "support/ooxml_oracle"

class V05EnterpriseFeaturesTest < Minitest::Test
  def teardown
    Oxcel.reset_config!
    Oxcel::Schema::Messages.reset_custom_catalogs!
  end

  def read_zip_entries(xlsx_bytes)
    oracle_errors = OoxmlOracle.validate(xlsx_bytes)
    assert_empty oracle_errors, "OOXML oracle errors: #{oracle_errors.join('; ')}"
    OoxmlOracle.extract_zip_entries(xlsx_bytes, [])
  end

  def test_i18n_error_codes_and_builtin_ja_en_catalog
    schema = Class.new do
      include Oxcel::Schema

      column :sku, header: "SKU", type: :string, required: true, pattern: /\ASKU-\d+\z/
      column :qty, header: "Qty", type: :integer, min: 1, max: 100
      column :price, header: "Price", type: :decimal
      column :rate, header: "Rate", type: :float
      column :ship_date, header: "Ship Date", type: :date
      column :created_at, header: "Created At", type: :datetime
      column :active, header: "Active", type: :boolean
      column :status, header: "Status", type: :string, in: %w[open closed]
      column :note, header: "Note", type: :string, validate: ->(v) { v == "bad" ? "custom problem" : (v == "no" ? false : true) }
    end

    bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Orders") do |s|
        s << ["SKU", "Qty", "Price", "Rate", "Ship Date", "Created At", "Active", "Status", "Note"]
        s << [nil, "abc", "not_dec", "not_flt", "not_date", "not_dt", "maybe", "pending", "bad"]
        s << ["BAD", 0, "10.0", "1.5", "2026-01-01", "2026-01-01 10:00:00", "true", "open", "no"]
        s << ["SKU-1", 200, "10.0", "1.5", "2026-01-01", "2026-01-01 10:00:00", "true", "open", "ok"]
      end
    end

    en_res = schema.import_bytes(bytes, locale: :en)
    assert en_res.invalid?
    codes = en_res.errors.map(&:code)
    assert_includes codes, :required
    assert_includes codes, :invalid_integer
    assert_includes codes, :invalid_decimal
    assert_includes codes, :invalid_float
    assert_includes codes, :invalid_date
    assert_includes codes, :invalid_datetime
    assert_includes codes, :invalid_boolean
    assert_includes codes, :inclusion
    assert_includes codes, :custom
    assert_includes codes, :pattern
    assert_includes codes, :min
    assert_includes codes, :max
    assert_includes codes, :invalid

    min_err = en_res.errors.find { |e| e.code == :min }
    assert_equal({ min: "1" }, min_err.params)
    assert_equal "must be >= 1", min_err.message
    assert_equal "1 以上で入力してください", min_err.format_message(locale: :ja)
    assert_equal :min, min_err.to_h[:code]
    assert_equal({ min: "1" }, min_err.to_h[:params])

    custom_err = en_res.errors.find { |e| e.code == :custom }
    assert_equal "custom problem", custom_err.message
    assert_equal "custom problem", custom_err.format_message(locale: :ja)

    ja_res = schema.import_bytes(bytes, locale: :ja)
    assert_equal :ja, ja_res.locale
    assert_equal "必須項目です", ja_res.errors.find { |e| e.code == :required }.message
    assert_equal "整数で入力してください", ja_res.errors.find { |e| e.code == :invalid_integer }.message
    assert_equal "100 以下で入力してください", ja_res.errors.find { |e| e.code == :max }.message
    assert_equal "次のいずれかを指定してください: open, closed", ja_res.errors.find { |e| e.code == :inclusion }.message

    ja_region = schema.import_bytes(bytes, locale: "ja-JP")
    assert_equal "必須項目です", ja_region.errors.find { |e| e.code == :required }.message
  end

  def test_i18n_locale_precedence_and_custom_catalog
    schema = Class.new do
      include Oxcel::Schema

      locale :ja
      column :code, header: "Code", type: :string, required: true
    end

    bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("S") do |s|
        s << %w[Code Note]
        s << [nil, "present"]
      end
    end

    assert_equal "必須項目です", schema.import_bytes(bytes).errors.first.message
    assert_equal "is required", schema.import_bytes(bytes, locale: :en).errors.first.message

    Oxcel::Schema::Messages.register(:fr, required: "est obligatoire")
    assert_includes Oxcel::Schema::Messages.available_locales, :fr
    assert_equal "est obligatoire", schema.import_bytes(bytes, locale: :fr).errors.first.message

    Oxcel.configure { |c| c.locale = :ja }
    schema_default = Class.new do
      include Oxcel::Schema

      column :code, header: "Code", type: :string, required: true
    end
    assert_equal "必須項目です", schema_default.import_bytes(bytes).errors.first.message
  end

  def test_header_errors_emit_codes_and_localized_messages
    schema = Class.new do
      include Oxcel::Schema

      column :id, header: "ID", type: :integer, required: true
    end

    bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("S") do |s|
        s << ["Other"]
        s << [1]
      end
    end

    res = schema.import_bytes(bytes, locale: :ja)
    assert res.invalid?
    assert_equal :missing_header, res.errors.first.code
    assert_includes res.errors.first.message, "必須ヘッダー"
  end

  def test_unique_constraint_exact_and_case_insensitive_and_streaming
    schema = Class.new do
      include Oxcel::Schema

      column :sku, header: "SKU", type: :string, required: true, unique: true
      column :email, header: "Email", type: :string, unique: :case_insensitive
      column :amount, header: "Amount", type: :decimal, unique: true
    end

    bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Items") do |s|
        s << %w[SKU Email Amount]
        s << ["A-001", "Alice@Example.com", "10.0"]
        s << ["A-002", nil, nil]
        s << ["A-001", "alice@example.com", "10.00"]
        s << ["A-003", nil, nil]
      end
    end

    res = schema.import_bytes(bytes)
    assert res.invalid?
    assert_equal 3, res.valid_count
    assert_equal 3, res.error_count

    res.errors.each do |err|
      assert_equal :duplicate, err.code
      assert_equal({ first_row: 2 }, err.params)
      assert_equal 4, err.row_number
      assert_equal "duplicate value (first seen at row 2)", err.message
      assert_equal "値が重複しています（最初の出現: 2行目）", err.format_message(locale: :ja)
    end
    assert_equal %i[sku email amount], res.errors.map(&:column)

    valid_rows = []
    stream_errors = []
    schema.each_valid_row_bytes(
      bytes,
      locale: :ja,
      on_error: ->(errs, line) { stream_errors << [line, errs] }
    ) do |row, line|
      valid_rows << [line, row[:sku]]
    end

    assert_equal [[2, "A-001"], [3, "A-002"], [5, "A-003"]], valid_rows
    assert_equal 1, stream_errors.size
    assert_equal 4, stream_errors.first[0]
    assert_equal [:duplicate, :duplicate, :duplicate], stream_errors.first[1].map(&:code)
    assert_equal "値が重複しています（最初の出現: 2行目）", stream_errors.first[1].first.message

    assert_raises(ArgumentError) do
      Class.new do
        include Oxcel::Schema

        column :x, unique: :bogus
      end
    end

    tpl_bytes = schema.template_bytes
    tpl_entries = read_zip_entries(tpl_bytes)
    comments_xml = tpl_entries.values_at(*tpl_entries.keys.grep(/comments\d+\.xml/)).join
    assert_includes comments_xml, "Unique"
  end

  def test_schema_result_error_workbook_with_highlights_notes_and_hyperlinks
    schema = Class.new do
      include Oxcel::Schema

      sheet_name "O'Reilly's Orders"
      header_row 3
      column :sku, header: "SKU", type: :string, required: true, unique: true
      column :qty, header: "Qty", type: :integer, required: true, min: 1
    end

    input_bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("O'Reilly's Orders") do |s|
        s << ["Monthly Report"]
        s << []
        s << %w[SKU Qty]
        s << ["SKU-1", 10]
        s << ["SKU-1", -5]
        s << [nil, "not_int"]
      end
    end

    res = schema.import_bytes(input_bytes)
    assert res.invalid?
    assert_equal 4, res.error_count

    err_xlsx = res.error_workbook
    assert_kind_of String, err_xlsx

    Oxcel.open_bytes(err_xlsx) do |reader|
      assert_equal ["O'Reilly's Orders", "_Errors"], reader.sheet_names

      data_rows = reader.read("O'Reilly's Orders", coerce_integers: true)
      assert_equal ["Monthly Report", nil], data_rows[0]
      assert_equal %w[SKU Qty], data_rows[2]
      assert_equal ["SKU-1", 10], data_rows[3]
      assert_equal ["SKU-1", -5], data_rows[4]
      assert_equal [nil, "not_int"], data_rows[5]

      err_rows = reader.read("_Errors", coerce_integers: true)
      assert_equal %w[Cell Row Column Code Value Message], err_rows[0]
      assert_equal 5, err_rows.size
      assert_equal 5, err_rows[1][1]
      assert_equal "sku", err_rows[1][2]
      assert_equal "duplicate", err_rows[1][3]

      formulas = reader.formulas("_Errors")
      assert_equal %|HYPERLINK("#'O''Reilly''s Orders'!A5","A5")|, formulas[[1, 0]]
      assert_equal %|HYPERLINK("#'O''Reilly''s Orders'!B5","B5")|, formulas[[2, 0]]
      assert_equal %|HYPERLINK("#'O''Reilly''s Orders'!A6","A6")|, formulas[[3, 0]]
      assert_equal %|HYPERLINK("#'O''Reilly''s Orders'!B6","B6")|, formulas[[4, 0]]
    end

    entries = read_zip_entries(err_xlsx)
    styles_xml = entries["xl/styles.xml"]
    assert_includes styles_xml, "FFC7CE"
    assert_includes styles_xml, "9C0006"

    comments_xml = entries.values_at(*entries.keys.grep(/comments\d+\.xml/)).join
    assert_includes comments_xml, 'ref="A5"'
    assert_includes comments_xml, 'ref="B5"'
    assert_includes comments_xml, 'ref="A6"'
    assert_includes comments_xml, 'ref="B6"'
    assert_includes comments_xml, "duplicate value (first seen at row 4)"
    assert_includes comments_xml, "must be &gt;= 1"
    assert_includes comments_xml, "is required"
    assert_includes comments_xml, "must be an integer"

    ja_err_xlsx = res.error_workbook(locale: :ja)
    Oxcel.open_bytes(ja_err_xlsx) do |reader|
      err_rows = reader.read("_Errors", coerce_integers: true)
      assert_equal %w[セル 行 列名 エラーコード 入力値 メッセージ], err_rows[0]
      assert_equal "値が重複しています（最初の出現: 4行目）", err_rows[1][5]
    end

    Dir.mktmpdir do |dir|
      out_path = File.join(dir, "errors.xlsx")
      returned = res.write_error_workbook(out_path)
      assert_equal out_path, returned
      assert File.exist?(out_path)
      assert_equal ["O'Reilly's Orders", "_Errors"], Oxcel.sheet_names(out_path)
    end
  end

  def test_error_workbook_sheet_collision_and_manual_result
    manual = Oxcel::Schema::Result.new(
      rows: [],
      errors: [
        Oxcel::Schema::Issue.new(
          row: 1,
          col: 2,
          column: :price,
          value: "oops",
          code: :invalid_integer,
          message: "must be an integer"
        )
      ],
      total_rows: 1,
      sheet_name: "_Errors"
    )

    bytes = manual.error_workbook
    Oxcel.open_bytes(bytes) do |reader|
      assert_equal ["_Errors", "_Oxcel_Errors"], reader.sheet_names
      formulas = reader.formulas("_Oxcel_Errors")
      assert_equal %|HYPERLINK("#'_Errors'!C2","C2")|, formulas[[1, 0]]
    end
  end

  def test_diff_result_to_xlsx_visual_diff_workbook
    left_bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Sales") do |s|
        s << %w[Item Qty Total]
        s << ["Apple", 10, Oxcel.formula("=B2*100")]
        s << ["Banana", 5, 500]
      end
    end

    right_bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Sales") do |s|
        s << %w[Item Qty Total]
        s << ["Apple", 12, Oxcel.formula("=B2*120")]
        s << ["Banana", nil, 500]
        s << ["Cherry", 3, 300]
      end
    end

    diff = Oxcel.diff(StringIO.new(left_bytes), StringIO.new(right_bytes), check_formulas: true)
    assert diff.different?

    xlsx_bytes = diff.to_xlsx
    assert_kind_of String, xlsx_bytes

    Oxcel.open_bytes(xlsx_bytes) do |reader|
      assert_equal ["Diff Summary", "Sales"], reader.sheet_names

      summary_rows = reader.read("Diff Summary", coerce_integers: true)
      assert_equal %w[Metric Value], summary_rows[0].first(2)
      assert_equal %w[Status Different], summary_rows[1].first(2)

      formulas = reader.formulas("Diff Summary")
      link_formulas = formulas.values.select { |f| f.include?("HYPERLINK(") }
      assert(link_formulas.any? { |f| f.include?("#'Sales'!B2") })
      assert(link_formulas.any? { |f| f.include?("#'Sales'!B3") })
      assert(link_formulas.any? { |f| f.include?("#'Sales'!A4") })

      sales_rows = reader.each_row("Sales", coerce_integers: true, preserve_leading_empty: true).to_a
      assert_equal "10 -> 12", sales_rows[1][1]
      assert_equal 5, sales_rows[2][1]
      assert_equal "Cherry", sales_rows[3][0]
    end

    entries = read_zip_entries(xlsx_bytes)
    styles_xml = entries["xl/styles.xml"]
    assert_includes styles_xml, "C6EFCE"
    assert_includes styles_xml, "FFC7CE"
    assert_includes styles_xml, "FFEB9C"

    comments_xml = entries.values_at(*entries.keys.grep(/comments\d+\.xml/)).join
    assert_includes comments_xml, "Modified"
    assert_includes comments_xml, "Removed"
    assert_includes comments_xml, "Added"
    assert_includes comments_xml, "Formula Diff"

    Dir.mktmpdir do |dir|
      out_path = File.join(dir, "diff.xlsx")
      returned = diff.to_xlsx(out_path)
      assert_equal out_path, returned
      assert File.exist?(out_path)
      assert_equal ["Diff Summary", "Sales"], Oxcel.sheet_names(out_path)
    end

    same_diff = Oxcel.diff(StringIO.new(left_bytes), StringIO.new(left_bytes))
    same_xlsx = same_diff.to_xlsx_bytes
    Oxcel.open_bytes(same_xlsx) do |reader|
      assert_equal ["Diff Summary"], reader.sheet_names
      rows = reader.read("Diff Summary")
      assert_equal %w[Status Identical], rows[1]
    end
  end
end
