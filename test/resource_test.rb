# frozen_string_literal: true

require "minitest/autorun"
require "tempfile"
require "date"
require "oxcel"

class OxcelResourceTest < Minitest::Test
  OrderRecord = Struct.new(:id, :customer_name, :amount, :ordered_on, :secret_note, keyword_init: true)

  class OrderExporter
    include Oxcel::Resource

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
    column :amount,     header: "金額",   width: 14, format: "#,##0", align: :right
    column :ordered_on, header: "注文日", width: 14, format: "yyyy/mm/dd"
    column :tax_amount, header: "税込金額", width: 14, format: "#,##0", align: :right do |order, params|
      (order.amount * (1 + (params[:tax_rate] || 0.1))).round
    end
    column :secret_note, header: "内部メモ", width: 20, if: ->(params) { params[:admin] }
  end

  class SummaryExporter
    include Oxcel::Resource

    sheet_name "サマリ"
    column :metric, header: "指標", width: 20
    column :value,  header: "値",   width: 15, format: "#,##0"
  end

  def sample_orders
    [
      OrderRecord.new(id: 1, customer_name: "株式会社A", amount: 1000, ordered_on: Date.new(2026, 12, 1), secret_note: "VIP"),
      OrderRecord.new(id: 2, customer_name: "株式会社B", amount: 2500, ordered_on: Date.new(2026, 12, 2), secret_note: "通常")
    ]
  end

  def test_declarative_resource_export_with_params_and_conditional_columns
    bytes_public = OrderExporter.new(sample_orders, params: { admin: false, tax_rate: 0.1 }).to_bytes
    rows_public = Oxcel.open_bytes(bytes_public).read("注文一覧", coerce_integers: true)

    assert_equal %w[ID 顧客名 金額 注文日 税込金額], rows_public[0]
    assert_equal [1, "株式会社A", 1000, Date.new(2026, 12, 1), 1100], rows_public[1]
    assert_equal [2, "株式会社B", 2500, Date.new(2026, 12, 2), 2750], rows_public[2]

    bytes_admin = OrderExporter.new(sample_orders, params: { admin: true, tax_rate: 0.08 }).to_bytes
    rows_admin = Oxcel.open_bytes(bytes_admin).read("注文一覧", coerce_integers: true)

    assert_equal %w[ID 顧客名 金額 注文日 税込金額 内部メモ], rows_admin[0]
    assert_equal [1, "株式会社A", 1000, Date.new(2026, 12, 1), 1080, "VIP"], rows_admin[1]
  end

  def test_resource_works_with_hashes_and_multi_sheet_composition
    Tempfile.create(["multi_sheet", ".xlsx"]) do |tmp|
      Oxcel.write(tmp.path, constant_memory: true) do |wb|
        OrderExporter.new(sample_orders).write_to(wb)
        SummaryExporter.new([
          { metric: "件数", value: 2 },
          { "metric" => "合計", "value" => 3500 }
        ]).write_to(wb)
      end

      reader = Oxcel.open(tmp.path)
      assert_equal %w[注文一覧 サマリ], reader.sheet_names
      assert_equal [["指標", "値"], ["件数", 2], ["合計", 3500]], reader.read("サマリ", coerce_integers: true)
    end
  end

  def test_resource_rejects_unknown_column_option
    assert_raises(ArgumentError) do
      Class.new do
        include Oxcel::Resource
        column :id, nonexistent_opt: 123
      end
    end
  end

  class ExtendedOrderExporter < OrderExporter
    sheet_name "拡張注文"
    column :tag, header: "タグ" do |_order, params = {}|
      params[:tag] || "default"
    end
  end

  def test_resource_inheritance_optional_params_and_empty_records
    bytes = ExtendedOrderExporter.new(sample_orders, params: { tag: "Q4" }).to_bytes
    rows = Oxcel.open_bytes(bytes).read("拡張注文", coerce_integers: true)
    assert_equal %w[ID 顧客名 金額 注文日 税込金額 タグ], rows[0]
    assert_equal "Q4", rows[1][5]

    empty_bytes = OrderExporter.new([]).to_bytes
    empty_rows = Oxcel.open_bytes(empty_bytes).read("注文一覧")
    assert_equal 1, empty_rows.size
    assert_equal %w[ID 顧客名 金額 注文日 税込金額], empty_rows[0]
  end
end
