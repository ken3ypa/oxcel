# frozen_string_literal: true

require "minitest/autorun"
require "oxcel"
require_relative "support/ooxml_oracle"

class OxcelB2bFeaturesTest < Minitest::Test
  include OoxmlOracle::Assertions
  def test_print_setup_borders_notes_dropdown_and_protection
    bytes = Oxcel.to_bytes do |wb|
      rich_style = wb.add_style(
        bold: true,
        italic: true,
        underline: :single,
        strikethrough: true,
        font_name: "Yu Gothic",
        font_size: 11,
        font_color: "#1F4E78",
        bg_color: "#EDF2F8",
        border_top: :thin,
        border_bottom: :double,
        border_left: :dashed,
        border_right: :medium,
        border_color: "#333333",
        align: :center,
        valign: :vcenter,
        text_wrap: true,
        indent: 1,
        rotation: 0,
        shrink: false
      )

      wb.add_sheet("請求書") do |s|
        s.tab_color("#1F4E78")
        s.gridlines(false)
        s.page_setup(
          orientation: :landscape,
          paper_size: :a4,
          fit_to_pages: [1, 0],
          repeat_rows: [0, 0],
          print_gridlines: true,
          header: "&C御請求書",
          footer: "&R&P / &N"
        )
        s.add_row(%w[品目 ステータス 金額], style: rich_style)
        s.add_row(["保守費用", "未払い", 50_000])
        s.add_note(1, 0, "毎月月末締め")
        s.add_dropdown(
          1, 1, 10, 1,
          %w[未払い 支払済 保留],
          input_title: "ステータス選択",
          input_message: "プルダウンから選択してください",
          error_message: "一覧から選択してください"
        )
        s.protect(password: "secret")
      end
    end

    assert_equal "PK\x03\x04".b, bytes.byteslice(0, 4)
    assert_valid_xlsx(bytes)
    rows = Oxcel.open_bytes(bytes).read("請求書", coerce_integers: true)
    assert_equal %w[品目 ステータス 金額], rows[0]
    assert_equal ["保守費用", "未払い", 50_000], rows[1]
  end

  def test_page_setup_validation
    wb = Oxcel::Workbook.new
    s = wb.add_sheet("Test")
    assert_raises(ArgumentError) { s.page_setup(orientation: :diagonal) }
    assert_raises(ArgumentError) { s.page_setup(paper_size: :b99) }
  end
end
