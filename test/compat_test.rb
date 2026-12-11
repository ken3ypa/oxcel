# frozen_string_literal: true

require "minitest/autorun"
require "tempfile"
require "oxcel"
require "oxcel/compat/caxlsx"
require "oxcel/compat/roo"
require_relative "support/ooxml_oracle"

class CompatTest < Minitest::Test
  include OoxmlOracle::Assertions
  def test_caxlsx_compat_package_styles_types_stream_and_diff_parity
    package = Oxcel::Compat::Caxlsx::Package.new(constant_memory: true)
    package.use_shared_strings = true
    package.use_autowidth = false

    header_style = package.workbook.styles.add_style(
      b: true,
      sz: 12,
      fg_color: "FFFFFFFF",
      bg_color: "FF1F4E78",
      alignment: { horizontal: :center, vertical: :center, wrap_text: true },
      border: { style: :thin, color: "000000", edges: %i[top bottom] }
    )
    code_style = package.workbook.styles.add_style(format_code: "@")

    package.workbook.add_worksheet(name: "店舗コード") do |sheet|
      sheet.column_widths(24, 18)
      sheet.add_row(%w[店舗名 店舗コード], style: header_style, types: %i[string string], height: 22)
      sheet.add_row(["渋谷本店", "00123"], style: [nil, code_style], types: %i[string string])
      sheet.add_row(["新宿店", 456], types: %i[string string])
    end

    bytes = package.to_stream.read
    assert bytes.start_with?("PK")
    assert_valid_xlsx(bytes)

    # Compare against equivalent native Oxcel output via Oxcel.diff
    native_bytes = Oxcel.to_bytes(constant_memory: true) do |wb|
      wb.add_sheet("店舗コード") do |s|
        s.add_row(%w[店舗名 店舗コード])
        s.add_row(["渋谷本店", "00123"])
        s.add_row(["新宿店", "456"])
      end
    end

    diff = Oxcel.diff(StringIO.new(bytes), StringIO.new(native_bytes))
    assert diff.identical?, diff.to_s

    rows = Oxcel.read(StringIO.new(bytes), coerce_integers: true)
    assert_equal "00123", rows[1][1]
    assert_equal "456", rows[2][1]
  end

  def test_caxlsx_compat_b2b_features_and_serialize
    Tempfile.create(["compat_caxlsx", ".xlsx"]) do |tmp|
      package = Oxcel::Compat::Caxlsx::Package.new(constant_memory: false)
      package.workbook.add_worksheet(name: "Report") do |sheet|
        sheet.merge_cells("A1:C1", "Monthly Report")
        sheet.add_row(%w[ID Status Amount])
        sheet.add_row([1, "Open", 1000])
        sheet.auto_filter = "A2:C3"
        sheet.sheet_view.pane do |p|
          p.state = :frozen
          p.y_split = 2
        end
        sheet.add_comment(ref: "B3", text: "Needs review")
        sheet.add_data_validation("B3:B10", type: :list, formula1: '"Open,Closed"')
      end

      assert_equal true, package.serialize(tmp.path)
      assert_valid_xlsx(tmp.path)
      Oxcel.open(tmp.path) do |reader|
        assert_equal ["Report"], reader.sheet_names
        assert_equal [[0, 0, 0, 2]], reader.merged_regions("Report")
        rows = reader.read("Report", coerce_integers: true)
        assert_equal "Monthly Report", rows[0][0]
        assert_equal [1, "Open", 1000], rows[2]
      end
    end
  end

  def test_roo_compat_1_indexed_streaming_and_parse
    Tempfile.create(["compat_roo", ".xlsx"]) do |tmp|
      Oxcel.write(tmp.path) do |wb|
        wb.add_sheet("Stores") do |s|
          s.add_row(["店舗名", "店舗コード", "人数"])
          s.add_row([" 渋谷本店 ", "S-001", 12])
          s.add_row(["新宿店", nil, 8])
        end
        wb.add_sheet("Second") do |s|
          s.add_row(["X"])
        end
      end

      xlsx = Oxcel::Compat::Roo::Spreadsheet.open(tmp.path)
      assert_equal %w[Stores Second], xlsx.sheets
      assert_equal "Stores", xlsx.default_sheet

      sheet = xlsx.sheet(0)
      assert_equal 1, sheet.first_row
      assert_equal 3, sheet.last_row
      assert_equal 1, sheet.first_column
      assert_equal 3, sheet.last_column
      assert_equal ["店舗名", "店舗コード", "人数"], sheet.row(1)
      assert_equal [" 渋谷本店 ", "S-001", 12], sheet.row(2)
      assert_equal "S-001", sheet.cell(2, 2)
      assert_equal "S-001", sheet.cell(2, "B")
      assert_equal 8, sheet.cell(3, "C")

      # Roo 4.0 parse(headers: true) includes header row at index 0
      parsed = sheet.parse(headers: true, clean: true)
      assert_equal 3, parsed.size
      assert_equal({ "店舗名" => "店舗名", "店舗コード" => "店舗コード", "人数" => "人数" }, parsed[0])
      assert_equal({ "店舗名" => "渋谷本店", "店舗コード" => "S-001", "人数" => 12 }, parsed[1])

      # Roo 4.0 parse(key: matcher) omits header row
      mapped = sheet.parse(name: "店舗名", code: /コード/, clean: true)
      assert_equal 2, mapped.size
      assert_equal({ name: "渋谷本店", code: "S-001" }, mapped[0])
      assert_equal({ name: "新宿店", code: nil }, mapped[1])

      # O(1) streaming with offset & max_rows
      streamed = []
      sheet.each_row_streaming(offset: 1, max_rows: 1) do |cells|
        assert_equal [2, 1], cells.first.coordinate
        streamed << cells.map(&:value)
      end
      assert_equal [[" 渋谷本店 ", "S-001", 12]], streamed

      xlsx.default_sheet = "Second"
      assert_equal ["X"], xlsx.row(1)
      assert_nil xlsx.close
    end
  end
end
