# frozen_string_literal: true

require "minitest/autorun"
require "bigdecimal"
require "date"
require "stringio"
require "zlib"
require "oxcel"

class RealworldExcelPatternsTest < Minitest::Test
  def build_xlsx_zip(entries)
    local_parts = +"".b
    central_parts = +"".b
    offset = 0

    entries.each do |name, raw_data|
      name_bytes = name.encode("UTF-8").b
      data = raw_data.b
      crc = Zlib.crc32(data)
      deflater = Zlib::Deflate.new(Zlib::DEFAULT_COMPRESSION, -Zlib::MAX_WBITS)
      compressed = deflater.deflate(data, Zlib::FINISH)
      deflater.close

      local_header = [
        0x04034b50, 20, 0, 8, 0, 0, crc, compressed.bytesize, data.bytesize, name_bytes.bytesize, 0
      ].pack("VvvvvvVVVvv")
      local_parts << local_header << name_bytes << compressed

      central_header = [
        0x02014b50, 20, 20, 0, 8, 0, 0, crc, compressed.bytesize, data.bytesize,
        name_bytes.bytesize, 0, 0, 0, 0, 0, offset
      ].pack("VvvvvvvVVVvvvvvVV")
      central_parts << central_header << name_bytes

      offset += local_header.bytesize + name_bytes.bytesize + compressed.bytesize
    end

    eocd = [
      0x06054b50, 0, 0, entries.size, entries.size, central_parts.bytesize, offset, 0
    ].pack("VvvvvVVv")

    local_parts + central_parts + eocd
  end

  def make_xlsx_from_rows(rows, sheet_name: "Sheet1")
    Oxcel.to_bytes do |wb|
      wb.add_sheet(sheet_name) do |s|
        rows.each { |r| s.add_row(r) }
      end
    end
  end

  def test_japanese_era_dates_valid_forms_and_datetime
    schema = Class.new do
      include Oxcel::Schema
      column :id, header: "ID", type: :integer, required: true
      column :d, header: "日付", type: :date, required: true
      column :dt, header: "日時", type: :datetime
    end

    rows = [
      %w[ID 日付 日時],
      [1, "令和元年5月1日", "令和元年5月1日 09:30:15"],
      [2, "令和6年12月12日 (木)", "令和６年１２月１２日（木曜日） 14:30"],
      [3, "R6.12.12", "R6.12.12 08:05:09"],
      [4, "Ｒ６．１２．１２", nil],
      [5, "H31/4/30", nil],
      [6, "平成元年1月8日", nil],
      [7, "S64.1.7", nil],
      [8, "昭和元年12月25日", nil],
      [9, "T15.12.25", nil],
      [10, "大正元年7月30日", nil],
      [11, "M45.7.30", nil],
      [12, "明治元年9月8日", nil],
      [13, "r1-5-1", nil]
    ]

    result = schema.import(StringIO.new(make_xlsx_from_rows(rows)))
    assert result.valid?, result.errors.map(&:message).inspect

    expected_dates = [
      Date.new(2019, 5, 1),
      Date.new(2024, 12, 12),
      Date.new(2024, 12, 12),
      Date.new(2024, 12, 12),
      Date.new(2019, 4, 30),
      Date.new(1989, 1, 8),
      Date.new(1989, 1, 7),
      Date.new(1926, 12, 25),
      Date.new(1926, 12, 25),
      Date.new(1912, 7, 30),
      Date.new(1912, 7, 30),
      Date.new(1868, 9, 8),
      Date.new(2019, 5, 1)
    ]
    assert_equal expected_dates, result.rows.map { |r| r[:d] }
    assert_equal Time.utc(2019, 5, 1, 9, 30, 15), result.rows[0][:dt]
    assert_equal Time.utc(2024, 12, 12, 14, 30, 0), result.rows[1][:dt]
    assert_equal Time.utc(2024, 12, 12, 8, 5, 9), result.rows[2][:dt]
  end

  def test_japanese_era_dates_reject_out_of_range_and_zero_year
    schema = Class.new do
      include Oxcel::Schema
      column :d, header: "日付", type: :date, required: true
    end

    invalid_inputs = [
      "令和元年4月30日",
      "R1.4.30",
      "H31/5/1",
      "H1.1.7",
      "S64.1.8",
      "T15.12.26",
      "M45.7.31",
      "M1.9.7",
      "令和0年5月1日",
      "R0.5.1",
      "令和6年2月30日"
    ]

    rows = [["日付"]] + invalid_inputs.map { |v| [v] }
    result = schema.import(StringIO.new(make_xlsx_from_rows(rows)))
    refute result.valid?
    assert_equal invalid_inputs.size, result.errors.size
    assert result.errors.all? { |e| e.code == :invalid_date }
  end

  def test_accounting_and_japanese_invoice_numeric_formats
    schema = Class.new do
      include Oxcel::Schema
      column :int_val, header: "整数", type: :integer, strip_commas: true, strip_currency: true
      column :flt_val, header: "小数", type: :float, strip_commas: true, strip_currency: true
      column :dec_val, header: "金額", type: :decimal, strip_commas: true, strip_currency: true
    end

    rows = [
      %w[整数 小数 金額],
      ["▲1,200", "▲1,200.5", "▲1,200.25"],
      ["△1,200", "△ 1,200.5", "△1,200.25"],
      ["(1,200)", "(1,200.5)", "（1,200.25）"],
      ["1,200円", "1,200.5円", "1,200.25円"],
      ["▲1,200円", "▲¥1,200.5", "¥▲1,200.25"],
      ["(1,200円)", "($1,200.5)", "$(1,200.25)"],
      ["(1,200)円", "(¥1,200.5)", "¥(1,200.25)"]
    ]

    result = schema.import(StringIO.new(make_xlsx_from_rows(rows)))
    assert result.valid?, result.errors.map(&:message).inspect

    assert_equal [-1200, -1200, -1200, 1200, -1200, -1200, -1200], result.rows.map { |r| r[:int_val] }
    assert_equal [-1200.5, -1200.5, -1200.5, 1200.5, -1200.5, -1200.5, -1200.5], result.rows.map { |r| r[:flt_val] }
    assert_equal(
      [
        BigDecimal("-1200.25"),
        BigDecimal("-1200.25"),
        BigDecimal("-1200.25"),
        BigDecimal("1200.25"),
        BigDecimal("-1200.25"),
        BigDecimal("-1200.25"),
        BigDecimal("-1200.25")
      ],
      result.rows.map { |r| r[:dec_val] }
    )
  end

  def test_accounting_numeric_respects_strip_currency_and_rejects_double_signs
    schema = Class.new do
      include Oxcel::Schema
      column :amount, header: "金額", type: :integer, strip_commas: true, strip_currency: false
    end

    valid_rows = [
      ["金額"],
      ["▲1,200"],
      ["△1,200"],
      ["(1,200)"]
    ]
    valid_result = schema.import(StringIO.new(make_xlsx_from_rows(valid_rows)))
    assert valid_result.valid?, valid_result.errors.map(&:message).inspect
    assert_equal [-1200, -1200, -1200], valid_result.rows.map { |r| r[:amount] }

    invalid_inputs = ["1,200円", "($1,200)", "▲¥1,200", "(-1,200)", "(+1,200)", "(▲1,200)", "▲-1,200", "()", "▲"]
    invalid_rows = [["金額"]] + invalid_inputs.map { |v| [v] }
    invalid_result = schema.import(StringIO.new(make_xlsx_from_rows(invalid_rows)))
    refute invalid_result.valid?
    assert_equal invalid_inputs.size, invalid_result.errors.size
  end

  def test_japanese_multiline_headers_and_invisible_characters
    schema = Class.new do
      include Oxcel::Schema
      column :order_no, header: "注文番号", type: :string, required: true
      column :customer_id, header: "顧客ID", type: :string, required: true
      column :order_code, header: "Order Code", type: :string, required: true
      column :amount, header: "金額", type: :integer, strip_commas: true, required: true
      column :date, header: "日付", type: :date
      column :active, header: "有効", type: :boolean
      column :note, header: "備考", type: :string
    end

    rows = [
      ["\uFEFF注文\n番号\u200B", "顧客\r\nID", "Order\nCode", "金額\n（税込）", "日\n付", "有\n効", "備\n考"],
      ["\uFEFFORD-001\u200B", "C-100", "EN-01", "\u200B1,200\uFEFF", "\uFEFFR6.12.12\u200B", "\u200Bはい\uFEFF", "👨‍👩‍👧‍👦"],
      ["ORD-002", "C-200", "EN-02", "300", "\u200B", "\uFEFF", "\u200B"]
    ]

    result = schema.import(StringIO.new(make_xlsx_from_rows(rows)))
    assert result.valid?, result.errors.map(&:message).inspect
    assert_equal 2, result.rows.size

    first = result.rows[0]
    assert_equal "ORD-001", first[:order_no]
    assert_equal "C-100", first[:customer_id]
    assert_equal "EN-01", first[:order_code]
    assert_equal 1200, first[:amount]
    assert_equal Date.new(2024, 12, 12), first[:date]
    assert_equal true, first[:active]
    assert_equal "👨‍👩‍👧‍👦", first[:note]

    second = result.rows[1]
    assert_nil second[:date]
    assert_nil second[:active]
    assert_nil second[:note]
  end

  def test_english_multiline_header_does_not_collapse_words
    schema = Class.new do
      include Oxcel::Schema
      column :order_code, header: "OrderCode", type: :string, required: true
    end

    rows = [
      ["Order\nCode"],
      ["EN-01"]
    ]

    result = schema.import(StringIO.new(make_xlsx_from_rows(rows)))
    refute result.valid?
    assert result.errors.any? { |e| e.code == :missing_header }
  end

  def test_dialect_namespace_prefixed_and_leading_slash_rels
    xlsx = build_xlsx_zip([
      ["[Content_Types].xml", <<~XML],
        <?xml version="1.0" encoding="UTF-8"?>
        <Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
          <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
          <Default Extension="xml" ContentType="application/xml"/>
          <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
          <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
        </Types>
      XML
      ["_rels/.rels", <<~XML],
        <?xml version="1.0" encoding="UTF-8"?>
        <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
          <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="/xl/workbook.xml"/>
        </Relationships>
      XML
      ["xl/workbook.xml", <<~XML],
        <?xml version="1.0" encoding="UTF-8"?>
        <x:workbook xmlns:x="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
          <x:sheets>
            <x:sheet name="NumbersExport" sheetId="1" r:id="rId1"/>
          </x:sheets>
        </x:workbook>
      XML
      ["xl/_rels/workbook.xml.rels", <<~XML],
        <?xml version="1.0" encoding="UTF-8"?>
        <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
          <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="/xl/worksheets/sheet1.xml"/>
        </Relationships>
      XML
      ["xl/worksheets/sheet1.xml", <<~XML]
        <?xml version="1.0" encoding="UTF-8"?>
        <x:worksheet xmlns:x="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
          <x:sheetData>
            <x:row r="1">
              <x:c t="inlineStr"><x:is><x:t>Name</x:t></x:is></x:c>
              <x:c t="inlineStr"><x:is><x:t>Qty</x:t></x:is></x:c>
            </x:row>
            <x:row r="2">
              <x:c t="inlineStr"><x:is><x:t>Widget</x:t></x:is></x:c>
              <x:c t="n"><x:v>42</x:v></x:c>
            </x:row>
          </x:sheetData>
        </x:worksheet>
      XML
    ])

    Oxcel.open(StringIO.new(xlsx)) do |reader|
      assert_equal ["NumbersExport"], reader.sheet_names
      expected = [["Name", "Qty"], ["Widget", 42]]
      assert_equal expected, reader.read("NumbersExport", coerce_integers: true)
      assert_equal expected, reader.each_row("NumbersExport", coerce_integers: true).to_a
    end
  end

  def test_dialect_uncached_formulas_phonetic_shared_strings_and_1900_leap_bug
    xlsx = build_xlsx_zip([
      ["[Content_Types].xml", <<~XML],
        <?xml version="1.0" encoding="UTF-8"?>
        <Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
          <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
          <Default Extension="xml" ContentType="application/xml"/>
          <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
          <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
          <Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/>
          <Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
        </Types>
      XML
      ["_rels/.rels", <<~XML],
        <?xml version="1.0" encoding="UTF-8"?>
        <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
          <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
        </Relationships>
      XML
      ["xl/workbook.xml", <<~XML],
        <?xml version="1.0" encoding="UTF-8"?>
        <workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
          <sheets>
            <sheet name="Dialect" sheetId="1" r:id="rId1"/>
          </sheets>
        </workbook>
      XML
      ["xl/_rels/workbook.xml.rels", <<~XML],
        <?xml version="1.0" encoding="UTF-8"?>
        <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
          <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
          <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/>
          <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
        </Relationships>
      XML
      ["xl/styles.xml", <<~XML],
        <?xml version="1.0" encoding="UTF-8"?>
        <styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
          <cellXfs count="2">
            <xf numFmtId="0" fontId="0" fillId="0" borderId="0"/>
            <xf numFmtId="14" fontId="0" fillId="0" borderId="0" applyNumberFormat="1"/>
          </cellXfs>
        </styleSheet>
      XML
      ["xl/sharedStrings.xml", <<~XML],
        <?xml version="1.0" encoding="UTF-8"?>
        <sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="2" uniqueCount="2">
          <si><t>東京</t><rPh sb="0" eb="2"><t>トウキョウ</t></rPh></si>
          <si><r><t xml:space="preserve">Hello </t></r><r><t>World</t></r></si>
        </sst>
      XML
      ["xl/worksheets/sheet1.xml", <<~XML]
        <?xml version="1.0" encoding="UTF-8"?>
        <worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
          <sheetData>
            <row r="1">
              <c r="A1" t="s"><v>0</v></c>
              <c r="B1" t="s"><v>1</v></c>
              <c r="C1"><f>A2+B2</f></c>
              <c r="D1" t="str"><f>A1&amp;B1</f><v>cached</v></c>
            </row>
            <row r="2">
              <c r="A2" s="1"><v>59</v></c>
              <c r="B2" s="1"><v>60</v></c>
              <c r="C2" s="1"><v>61</v></c>
            </row>
          </sheetData>
        </worksheet>
      XML
    ])

    Oxcel.open(StringIO.new(xlsx)) do |reader|
      rows = reader.read("Dialect", coerce_integers: true)
      assert_equal "東京", rows[0][0]
      assert_equal "Hello World", rows[0][1]
      assert_nil rows[0][2]
      assert_equal "cached", rows[0][3]

      assert_equal Date.new(1900, 2, 28), rows[1][0]
      assert_equal Date.new(1900, 3, 1), rows[1][2]
      refute_nil rows[1][1]

      streamed = reader.each_row("Dialect", coerce_integers: true, pad_to: 4).to_a
      assert_equal rows, streamed

      formulas = reader.formulas("Dialect")
      assert_equal "A2+B2", formulas[[0, 2]]
      assert_equal "A1&B1", formulas[[0, 3]]
    end
  end
end
