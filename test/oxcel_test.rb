# frozen_string_literal: true

require "minitest/autorun"
require "tempfile"
require "pathname"
require "stringio"
require "date"
require "bigdecimal"
require "oxcel"
require_relative "support/ooxml_oracle"

class OxcelTest < Minitest::Test
  include OoxmlOracle::Assertions
  def test_write_and_read_roundtrip_with_types_dates_formulas_and_metadata
    Tempfile.create(["oxcel_test", ".xlsx"]) do |tmp|
      Oxcel.write(tmp.path) do |wb|
        title = wb.add_style(bold: true, font_size: 14, bg_color: "#1F4E78", font_color: "#FFFFFF", align: :center)
        header = wb.add_style(bold: true, bg_color: "#D9E1F2", border: :thin, align: :center)
        money = wb.add_style(num_format: "#,##0", align: :right)
        jp_date = wb.add_style(num_format: "yyyy/mm/dd")
        highlight = wb.add_style(bold: true, font_color: "#C00000")

        wb.add_sheet("売上データ") do |s|
          s.row_height(0, 26)
          s.merge_range(0, 0, 0, 5, "2026年12月 売上レポート", style: title)
          s.freeze_panes(2, 0)
          s.column_widths(8, 22, 14, 14, 22, 24)
          s.add_row(%w[ID 商品名 金額 販売日 記録時刻 リンク], style: header)
          s.add_row(
            [
              1,
              "コーヒー豆",
              1200,
              Date.new(2026, 12, 6),
              Time.utc(2026, 12, 6, 9, 30, 0),
              Oxcel.link("https://example.com/coffee", "詳細")
            ],
            styles: [nil, nil, money, jp_date, nil, nil]
          )
          s.add_row([
            2,
            Oxcel.cell("抹茶ラテ", style: highlight),
            BigDecimal("580.5"),
            Date.new(2026, 12, 7),
            nil,
            nil
          ])
          s.add_row([nil, "合計", Oxcel.formula("=SUM(C3:C4)"), nil, nil, nil])
          s.autofilter(1, 0, 3, 5)
          s.autofit
        end

        wb.add_sheet("Summary") do |s|
          s.write_cell(0, 0, "Total Sheets")
          s.write_cell(0, 1, 2)
        end
      end

      assert_valid_xlsx(tmp.path)
      reader = Oxcel.open(Pathname.new(tmp.path))
      assert_equal ["売上データ", "Summary"], reader.sheet_names
      assert_equal [5, 6], reader.dimensions("売上データ")

      meta = reader.sheets_metadata
      assert_equal 2, meta.size
      assert_equal({ name: "売上データ", visibility: :visible, type: :worksheet }, meta[0])

      # Merged cell range inspection
      assert_equal [[0, 0, 0, 5]], reader.merged_regions("売上データ")

      # Formula extraction ({ [row, col] => formula })
      formulas = reader.formulas("売上データ")
      assert_equal({ [4, 2] => "SUM(C3:C4)" }, formulas)

      # Smart Date vs Time restoration
      rows = reader.read("売上データ", coerce_integers: true)
      assert_equal 5, rows.size
      assert_equal "2026年12月 売上レポート", rows[0][0]
      assert_equal 1, rows[2][0]
      assert_equal "コーヒー豆", rows[2][1]
      assert_equal 1200, rows[2][2]
      assert_equal Date.new(2026, 12, 6), rows[2][3]
      assert_instance_of Date, rows[2][3]
      assert_equal Time.utc(2026, 12, 6, 9, 30, 0), rows[2][4]
      assert_instance_of Time, rows[2][4]
      assert_equal "詳細", rows[2][5]
      assert_equal 580.5, rows[3][2]

      summary = reader.read(1, coerce_integers: true)
      assert_equal [["Total Sheets", 2]], summary
    end
  end

  def test_extensionless_tempfile_and_explicit_format
    bytes = Oxcel.to_bytes { |wb| wb.add_sheet("Upload") { |s| s << ["ok", 123] } }

    Tempfile.create("uploaded_without_ext", binmode: true) do |tmp|
      tmp.write(bytes)
      tmp.flush

      # Auto-detect via magic bytes even without .xlsx extension
      assert_equal [["ok", 123]], Oxcel.read(tmp.path, coerce_integers: true)
      # Explicit format override
      assert_equal [["ok", 123]], Oxcel.read(tmp.path, format: :xlsx, coerce_integers: true)
      # Tempfile directly (#to_path)
      assert_equal [["ok", 123]], Oxcel.read(tmp, coerce_integers: true)
    end
  end

  def test_error_handling_and_edge_cases
    # Custom Oxcel::Error hierarchy
    assert_operator Oxcel::FileError, :<, Oxcel::Error
    assert_operator Oxcel::ClosedWorkbookError, :<, Oxcel::Error

    assert_raises(Oxcel::FileError) { Oxcel.open("/nonexistent/path/file.xlsx") }
    assert_raises(Oxcel::FileError) { Oxcel.open_bytes("not an xlsx file") }
    assert_raises(ArgumentError) { Oxcel.open_bytes("x", format: :invalid) }

    wb = Oxcel::Workbook.new
    # 3-digit hex expansion (#FFF -> #FFFFFF) works; malformed lengths raise ArgumentError
    assert_kind_of Oxcel::Style, wb.add_style(bg_color: "#FFF", font_color: "000")
    assert_raises(ArgumentError) { wb.add_style(bg_color: "zzzzzz") }
    assert_raises(ArgumentError) { wb.add_style(bg_color: "#12345") }
    assert_raises(ArgumentError) { wb.add_style(bg_color: "#1234567") }
    assert_raises(ArgumentError) { wb.add_style(align: :invalid) }
    assert_raises(ArgumentError) { wb.add_style(border: :invalid) }

    # Cross-workbook Style guard
    wb2 = Oxcel::Workbook.new
    foreign_style = wb2.add_style(bold: true)
    sheet = wb.add_sheet("One")
    assert_raises(ArgumentError) { sheet.add_row([1], style: foreign_style) }

    # Non-UTF-8 (Shift_JIS) string auto-transcoding
    sjis = "株式会社テスト".encode(Encoding::Shift_JIS)
    sheet.add_row([sjis])

    bytes = wb.to_bytes
    assert_equal [["株式会社テスト"]], Oxcel.open_bytes(bytes).read

    # Closed workbook raises Oxcel::ClosedWorkbookError (< Oxcel::Error)
    assert_raises(Oxcel::ClosedWorkbookError) { wb.to_bytes }
  end
end
