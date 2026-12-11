# frozen_string_literal: true

require "minitest/autorun"
require "tempfile"
require "date"
require "oxcel"
require_relative "support/ooxml_oracle"

class OxcelExporterTest < Minitest::Test
  include OoxmlOracle::Assertions
  OrderRecord = Struct.new(:id, :customer_name, :amount, :ordered_on, :secret_note, keyword_init: true)

  class OrderExporter
    include Oxcel::Exporter

    sheet_name "注文一覧"
    constant_memory true
    freeze_header true
    autofilter true
    header_height 24
    header_style bold: true, bg_color: "#1F4E78", font_color: "#FFFFFF", align: :center
    tab_color "#1F4E78"
    page_setup orientation: :landscape, paper_size: :a4, fit_to_pages: [1, 0], repeat_rows: [0, 0]

    column :id,         header: "ID",     width: 10
    column :customer,   header: "顧客名", width: 24 do |order|
      order.customer_name
    end
    column :amount,     header: "金額",   width: 14, num_format: "#,##0", align: :right
    column :ordered_on, header: "注文日", width: 14, num_format: "yyyy/mm/dd"
    column :tax_amount, header: "税込金額", width: 14, num_format: "#,##0", align: :right do |order, params|
      (order.amount * (1 + (params[:tax_rate] || 0.1))).round
    end
    column :secret_note, header: "内部メモ", width: 20, if: ->(params) { params[:admin] }
  end

  class SummaryExporter
    include Oxcel::Exporter

    sheet_name "サマリ"
    column :metric, header: "指標", width: 20
    column :value,  header: "値",   width: 15, num_format: "#,##0"
  end

  def sample_orders
    [
      OrderRecord.new(id: 1, customer_name: "株式会社A", amount: 1000, ordered_on: Date.new(2026, 12, 1), secret_note: "VIP"),
      OrderRecord.new(id: 2, customer_name: "株式会社B", amount: 2500, ordered_on: Date.new(2026, 12, 2), secret_note: "通常")
    ]
  end

  def test_declarative_exporter_with_params_and_conditional_columns
    bytes_public = OrderExporter.new(sample_orders, params: { admin: false, tax_rate: 0.1 }).to_bytes
    assert_valid_xlsx(bytes_public)
    rows_public = Oxcel.open_bytes(bytes_public).read("注文一覧", coerce_integers: true)

    assert_equal %w[ID 顧客名 金額 注文日 税込金額], rows_public[0]
    assert_equal [1, "株式会社A", 1000, Date.new(2026, 12, 1), 1100], rows_public[1]
    assert_equal [2, "株式会社B", 2500, Date.new(2026, 12, 2), 2750], rows_public[2]

    bytes_admin = OrderExporter.new(sample_orders, params: { admin: true, tax_rate: 0.08 }).to_bytes
    assert_valid_xlsx(bytes_admin)
    rows_admin = Oxcel.open_bytes(bytes_admin).read("注文一覧", coerce_integers: true)

    assert_equal %w[ID 顧客名 金額 注文日 税込金額 内部メモ], rows_admin[0]
    assert_equal [1, "株式会社A", 1000, Date.new(2026, 12, 1), 1080, "VIP"], rows_admin[1]
  end

  def test_exporter_works_with_hashes_and_multi_sheet_composition
    Tempfile.create(["multi_sheet", ".xlsx"]) do |tmp|
      Oxcel.write(tmp.path, constant_memory: true) do |wb|
        OrderExporter.new(sample_orders).write_to(wb)
        SummaryExporter.new([
          { metric: "件数", value: 2 },
          { "metric" => "合計", "value" => 3500 }
        ]).write_to(wb)
      end

      assert_valid_xlsx(tmp.path)
      reader = Oxcel.open(tmp.path)
      assert_equal %w[注文一覧 サマリ], reader.sheet_names
      assert_equal [["指標", "値"], ["件数", 2], ["合計", 3500]], reader.read("サマリ", coerce_integers: true)
    end
  end

  def test_exporter_rejects_unknown_column_option_and_legacy_format_alias
    assert_raises(ArgumentError) do
      Class.new do
        include Oxcel::Exporter
        column :id, nonexistent_opt: 123
      end
    end

    assert_raises(ArgumentError) do
      Class.new do
        include Oxcel::Exporter
        column :amount, format: "#,##0"
      end
    end

    assert_raises(ArgumentError) do
      Oxcel.to_bytes { |wb| wb.add_style(format: "#,##0") }
    end
  end

  class ExtendedOrderExporter < OrderExporter
    sheet_name "拡張注文"
    column :tag, header: "タグ" do |_order, params = {}|
      params[:tag] || "default"
    end
  end

  def test_exporter_inheritance_optional_params_and_empty_records
    bytes = ExtendedOrderExporter.new(sample_orders, params: { tag: "Q4" }).to_bytes
    assert_valid_xlsx(bytes)
    rows = Oxcel.open_bytes(bytes).read("拡張注文", coerce_integers: true)
    assert_equal %w[ID 顧客名 金額 注文日 税込金額 タグ], rows[0]
    assert_equal "Q4", rows[1][5]

    empty_bytes = OrderExporter.new([]).to_bytes
    assert_valid_xlsx(empty_bytes)
    empty_rows = Oxcel.open_bytes(empty_bytes).read("注文一覧")
    assert_equal 1, empty_rows.size
    assert_equal %w[ID 顧客名 金額 注文日 税込金額], empty_rows[0]
  end

  def test_schema_strip_currency_is_separate_from_strip_commas
    commas_only = Class.new do
      include Oxcel::Schema
      column :amount, type: :integer, strip_commas: true
    end
    currency_and_commas = Class.new do
      include Oxcel::Schema
      column :amount, type: :integer, strip_commas: true, strip_currency: true
    end

    bytes = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("S") do |s|
        s.add_row(["amount"])
        s.add_row(["1,250"])
        s.add_row(["¥1,250"])
      end
    end

    res_commas = commas_only.import(StringIO.new(bytes))
    assert res_commas.invalid?
    assert_equal 1, res_commas.valid_count
    assert_equal 1250, res_commas.rows[0][:amount]
    assert_equal "A3", res_commas.errors[0].cell_ref
    assert_equal 2, res_commas.errors[0].row
    assert_equal 3, res_commas.errors[0].row_number

    res_both = currency_and_commas.import(StringIO.new(bytes))
    assert res_both.valid?, res_both.to_s
    assert_equal [1250, 1250], res_both.rows.map { |r| r[:amount] }
  end

  def test_template_render_uses_to_keyword_and_workbook_helpers
    template_bytes = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("Invoice") { |s| s.add_row(["Hello {{name}}"]) }
      wb.add_sheet("HiddenMeta", hidden: true) { |s| s.add_row(["secret"]) }
    end

    Oxcel.open_bytes(template_bytes) do |reader|
      meta = reader.sheets_metadata
      assert_equal :visible, meta[0][:visibility]
      assert_equal :hidden, meta[1][:visibility]
    end

    Tempfile.create(["rendered_template", ".xlsx"]) do |tmp|
      returned = Oxcel::Template.render(template_bytes, { name: "Oxcel" }, to: tmp.path)
      assert_valid_xlsx(tmp.path)
      assert_equal tmp.path, returned
      assert_equal [["Hello Oxcel"]], Oxcel.read(tmp.path, sheet: "Invoice")
    end
  end
end
