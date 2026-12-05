# frozen_string_literal: true

require "minitest/autorun"
require "tempfile"
require "stringio"
require "date"
require "bigdecimal"
require "oxcel"

class OxcelTest < Minitest::Test
  def test_write_and_read_roundtrip_with_types_dates_and_styles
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

      reader = Oxcel.open(tmp.path)
      assert_equal ["売上データ", "Summary"], reader.sheet_names
      assert_equal [5, 6], reader.dimensions("売上データ")

      rows = reader.read("売上データ", coerce_integers: true)
      assert_equal 5, rows.size
      assert_equal "2026年12月 売上レポート", rows[0][0]
      assert_equal %w[ID 商品名 金額 販売日 記録時刻 リンク], rows[1]
      assert_equal 1, rows[2][0]
      assert_equal "コーヒー豆", rows[2][1]
      assert_equal 1200, rows[2][2]
      assert_equal Time.utc(2026, 12, 6, 0, 0, 0), rows[2][3]
      assert_equal Time.utc(2026, 12, 6, 9, 30, 0), rows[2][4]
      assert_equal "詳細", rows[2][5]
      assert_equal 580.5, rows[3][2]

      summary = reader.read(1, coerce_integers: true)
      assert_equal [["Total Sheets", 2]], summary
    end
  end

  def test_streaming_each_row_and_each_hash_options
    bytes = Oxcel.to_bytes(constant_memory: true) do |wb|
      wb.add_sheet("Users") do |s|
        s.add_row(%w[id name score active])
        s.stream((1..50)) { |i| [i, "User #{i}", i * 1.5, i.even?] }
      end
    end

    # Read directly from memory bytes (zero tempfiles)
    count = 0
    Oxcel.open_bytes(bytes) do |reader|
      reader.each_row { |_row| count += 1 }
    end
    assert_equal 51, count

    # Read from StringIO with symbolize_keys + coerce_integers
    io = StringIO.new(bytes)
    hashes = Oxcel.each_hash(io, coerce_integers: true, symbolize_keys: true).to_a
    assert_equal 50, hashes.size
    assert_equal({ id: 1, name: "User 1", score: 1.5, active: false }, hashes.first)
    assert_equal({ id: 50, name: "User 50", score: 75, active: true }, hashes.last)
  end

  def test_skip_empty_rows
    bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Sparse") do |s|
        s.add_row(%w[a b])
        s.add_row([nil, nil])
        s.add_row([1, 2])
      end
    end

    all_rows = Oxcel.open_bytes(bytes).each_row(skip_empty: false).to_a
    non_empty = Oxcel.open_bytes(bytes).each_row(skip_empty: true).to_a
    assert_equal 3, all_rows.size
    assert_equal 2, non_empty.size
  end

  def test_error_handling
    assert_raises(RuntimeError) { Oxcel.open("/nonexistent/path/file.xlsx") }
    assert_raises(RuntimeError) { Oxcel.open_bytes("not an xlsx file") }

    wb = Oxcel::Workbook.new
    assert_raises(ArgumentError) { wb.add_style(bg_color: "zzzzzz") }
    assert_raises(ArgumentError) { wb.add_style(align: :invalid) }
    assert_raises(ArgumentError) { wb.add_style(border: :invalid) }

    wb.add_sheet("One") { |s| s.add_row([1]) }
    wb.to_bytes
    assert_raises(RuntimeError) { wb.to_bytes }
  end
end
