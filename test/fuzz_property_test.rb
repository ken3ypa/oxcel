# frozen_string_literal: true

require "minitest/autorun"
require "date"
require "fileutils"
require "stringio"
require "tempfile"
require "tmpdir"
require "oxcel"
require "oxcel/compat/caxlsx"
require "oxcel/compat/roo"
require_relative "support/ooxml_oracle"

class FuzzPropertyTest < Minitest::Test
  include OoxmlOracle::Assertions
  def test_property_a1_roundtrip_and_fuzz
    rng = Random.new(0xA1_0001)
    iters = (ENV["OXCEL_FUZZ_ITERS"] || 500).to_i

    iters.times do
      row = rng.rand(0..1_048_575)
      col = rng.rand(0..16_383)
      letters = Oxcel::A1.col_to_letters(col)
      assert_equal col, Oxcel::A1.letters_to_col(letters)
      assert_equal col, Oxcel::A1.letters_to_col(letters.downcase)

      ref = Oxcel::A1.format_cell(row, col)
      assert_equal [row, col], Oxcel::A1.parse_cell(ref)
      assert_equal [row, col], Oxcel::A1.parse_cell("$#{letters}$#{row + 1}")
    end

    assert_raises(ArgumentError) { Oxcel::A1.col_to_letters(-1) }
    assert_raises(ArgumentError) { Oxcel::A1.col_to_letters(16_384) }
    assert_raises(ArgumentError) { Oxcel::A1.format_cell(1_048_576, 0) }
    assert_raises(ArgumentError) { Oxcel::A1.parse_cell("A1048577") }
    assert_raises(ArgumentError) { Oxcel::A1.parse_cell("XFE1") }

    alphabet = %w[A Z a z 0 1 9 $ : ! _ - \x00 \n あ 😀]
    (iters / 2).times do
      str = Array.new(rng.rand(0..12)) { alphabet[rng.rand(alphabet.size)] }.join
      begin
        r, c = Oxcel::A1.parse_cell(str)
        assert_includes 0..1_048_575, r
        assert_includes 0..16_383, c
      rescue ArgumentError
        assert true
      end
    end
  end

  def test_property_workbook_reader_roundtrip_both_memory_modes
    rng = Random.new(0xB00C_0002)
    [true, false].each do |cm|
      [true, false].each do |esc|
        expected = Array.new(25) do
          Array.new(6) do
            case rng.rand(7)
            when 0 then rng.rand(-100_000..100_000)
            when 1 then (rng.rand(-1000.0..1000.0) * 100).round / 100.0
            when 2 then rng.rand(2) == 0
            when 3 then Date.new(rng.rand(1950..2050), rng.rand(1..12), rng.rand(1..28))
            when 4 then Time.utc(rng.rand(1970..2040), rng.rand(1..12), rng.rand(1..28), rng.rand(0..23), rng.rand(0..59), rng.rand(0..59))
            when 5 then nil
            else
              samples = ["hello", "日本語テスト", "😀🎉", "  padded  ", "line1\nline2", "=1+1", "\x01=CMD()"]
              samples[rng.rand(samples.size)]
            end
          end
        end

        bytes = Oxcel.to_bytes(constant_memory: cm, escape_formulas: esc) do |wb|
          wb.add_sheet("S") do |s|
            expected.each { |row| s.add_row(row) }
          end
        end

        actual = Oxcel.read(StringIO.new(bytes), coerce_integers: true)
        expected.each_with_index do |exp_row, r_idx|
          act_row = actual[r_idx] || []
          exp_row.each_with_index do |exp, c_idx|
            got = act_row[c_idx]
            if exp.is_a?(String) && esc && exp.match?(/\A[\x00-\x08\x0B\x0C\x0E-\x1F]*[=+\-@\t\r\n]/)
              assert_equal "'#{exp}", got, "cm=#{cm} esc=#{esc} cell=[#{r_idx},#{c_idx}]"
            elsif exp.is_a?(Float)
              assert_in_delta exp, got.to_f, 1e-9
            elsif exp.is_a?(Time)
              assert_in_delta exp.to_f, got.to_f, 1.0
            elsif exp.nil?
              assert_nil got, "cm=#{cm} esc=#{esc} cell=[#{r_idx},#{c_idx}]"
            else
              assert_equal exp, got, "cm=#{cm} esc=#{esc} cell=[#{r_idx},#{c_idx}]"
            end
          end
        end
      end
    end
  end

  def test_property_diff_reflexivity_symmetry_and_max_diffs_zero
    rng = Random.new(0xD1FF_0003)
    20.times do
      rows_a = Array.new(4) { Array.new(3) { rng.rand(0..5) } }
      rows_b = Array.new(4) { Array.new(3) { rng.rand(0..5) } }
      bytes_a = Oxcel.to_bytes { |w| w.add_sheet("S") { |s| rows_a.each { |r| s.add_row(r) } } }
      bytes_b = Oxcel.to_bytes { |w| w.add_sheet("S") { |s| rows_b.each { |r| s.add_row(r) } } }

      assert Oxcel.diff(StringIO.new(bytes_a), StringIO.new(bytes_a)).identical?
      ab = Oxcel.diff(StringIO.new(bytes_a), StringIO.new(bytes_b))
      ba = Oxcel.diff(StringIO.new(bytes_b), StringIO.new(bytes_a))
      assert_equal ab.identical?, ba.identical?
      assert_equal ab.differences.size, ba.differences.size

      if ab.different?
        zero = Oxcel.diff(StringIO.new(bytes_a), StringIO.new(bytes_b), max_diffs: 0)
        assert zero.different?
        assert zero.truncated?
        assert_empty zero.differences
      end
    end
  end

  def test_property_schema_fuzz_utc_utf16_and_strict_date_anchoring
    schema_cls = Class.new do
      include Oxcel::Schema

      column :s, header: "😀" * 20, in: %w[open closed]
      column :i, type: :integer, normalize_zenkaku: true, strip_commas: true
      column :f, type: :float, strip_commas: true
      column :dec, type: :decimal, strip_commas: true
      column :d, type: :date
      column :dt, type: :datetime, min: Time.utc(2026, 4, 1)
      column :b, type: :boolean
    end

    tpl = schema_cls.template_bytes
    assert tpl.start_with?("PK")

    bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("S") do |s|
        s.add_row(["😀" * 20, "i", "f", "dec", "d", "dt", "b"])
        s.add_row(["open", "100", "1.5", "2.5", "2026-04-01", "2026-04-01 00:00:00", "true"])
        s.add_row(["open", "100", "1.5", "2.5", "2026年4月1日", "2026年4月1日 00:00:00", "yes"])
        s.add_row(["open", "100", "1.5", "2.5", "hello 2026-04-01 world", "2026-04-01 garbage", "true"])
      end
    end

    res = schema_cls.import(StringIO.new(bytes))
    assert_equal 2, res.valid_count
    assert_equal Time.utc(2026, 4, 1, 0, 0, 0), res.rows[0][:dt]
    assert_equal Time.utc(2026, 4, 1, 0, 0, 0), res.rows[1][:dt]
    assert_equal %i[d dt], res.errors.map(&:column)

    rng = Random.new(0x5C4E_0004)
    tokens = ["", " ", "0", "-1", "NaN", "Infinity", "2026-02-29", "abc 2026-01-01", "TRUE", "はい", "１２３", "😀", "\x00bad", "x" * 200]
    fuzz_bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("S") do |s|
        s.add_row(["😀" * 20, "i", "f", "dec", "d", "dt", "b"])
        80.times do
          s.add_row(Array.new(7) { tokens[rng.rand(tokens.size)] })
        end
      end
    end
    fuzz_res = schema_cls.import(StringIO.new(fuzz_bytes), max_errors: nil)
    assert_equal 80, fuzz_res.total_rows
    refute fuzz_res.truncated?
  end

  def test_concurrent_readers_and_early_break_recovery
    bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("S") do |s|
        200.times { |i| s.add_row([i, "row-#{i}"]) }
      end
    end

    threads = Array.new(4) do
      Thread.new do
        Oxcel.open_bytes(bytes) do |reader|
          seen = []
          reader.each_row("S", coerce_integers: true) do |row|
            seen << row
            break if seen.size == 5
          end
          assert_equal 5, seen.size
          all = reader.read("S", coerce_integers: true)
          assert_equal 200, all.size
          assert_equal [199, "row-199"], all.last
        end
      end
    end
    threads.each(&:join)
  end

  def test_excel_spec_fixes_writer_rich_resource_and_compat
    cm_bytes = Oxcel.to_bytes(constant_memory: true, escape_formulas: true) do |wb|
      wb.add_sheet("CM") do |s|
        s.add_row(["A very long header string for constant memory autofit testing"])
        s.add_row(["x"])
        assert_raises(Oxcel::Error) { s.write_cell(0, 0, "stale") }
        assert_raises(Oxcel::Error) { s.row_height(0, 20) }
        assert_raises(Oxcel::Error) { s.merge_range(0, 0, 0, 1, "stale") }
        assert_raises(Oxcel::Error) { s.add_table(0, 0, 1, 0, headers: ["New"]) }
        s.autofit
      end
    end
    cm_xml = read_zip_entry(cm_bytes, "xl/worksheets/sheet1.xml")
    width_match = cm_xml.match(/<col[^>]*width="([0-9.]+)"/)
    refute_nil width_match
    assert_operator width_match[1].to_f, :>, 20.0

    wb = Oxcel::Workbook.new(constant_memory: false, escape_formulas: true)
    s = wb.add_sheet("S")
    bold = wb.add_style(bold: true)
    s.add_row([Oxcel.rich_text([["\x01", nil], ["=CMD()", bold]])])
    s.add_row(["v"])
    s.add_table(0, 1, 1, 1, headers: ["\x01=EVIL()"])
    assert_raises(ArgumentError) { s.add_dropdown(0, 0, 2, 0, ["A, B", "C"]) }
    assert_raises(ArgumentError) { s.page_setup(header: "x" * 256) }
    assert_raises(ArgumentError) { s.page_setup(footer: "😀" * 128) }
    esc_bytes = wb.to_bytes
    esc_rows = Oxcel.read(StringIO.new(esc_bytes))
    assert_equal "'\x01=CMD()", esc_rows[0][0]
    assert_equal "'\x01=EVIL()", esc_rows[0][1]

    fake_model_cls = Class.new do
      def self.in_batches(of: 1000)
        raise "fast_pluck must not run on virtual columns"
      end

      def self.pluck(*_cols)
        raise "fast_pluck must not run on virtual columns"
      end

      def self.column_names
        %w[id]
      end

      def self.each
        yield({ id: 1, full_name: "Alice" })
      end
    end
    res_cls = Class.new do
      include Oxcel::Exporter

      fast_pluck true
      column :id
      column :full_name
    end
    assert_equal [%w[id full_name], [1, "Alice"]], Oxcel.read(StringIO.new(res_cls.new(fake_model_cls).to_bytes), coerce_integers: true)

    joined_rel = Class.new do
      def in_batches(of: 1000)
        raise "fast_pluck must not run on joined relations"
      end

      def pluck(*_cols)
        raise "fast_pluck must not run on joined relations"
      end

      def joins_values
        [:customer]
      end

      def each
        yield({ id: 7, full_name: "Bob" })
      end
    end.new
    assert_equal [%w[id full_name], [7, "Bob"]], Oxcel.read(StringIO.new(res_cls.new(joined_rel).to_bytes), coerce_integers: true)

    pkg = Oxcel::Compat::Caxlsx::Package.new(constant_memory: true)
    pkg.workbook.add_worksheet(name: "S") do |sh|
      rot_style = pkg.workbook.styles.add_style(alignment: { text_rotation: 180 })
      vert_style = pkg.workbook.styles.add_style(alignment: { text_rotation: 255 })
      sh.add_row([1000, nil], style: [rot_style, vert_style])
      sh.merge_cells("A1:B1")
    end
    cax_bytes = pkg.to_stream.read
    cax_rows = Oxcel.read(StringIO.new(cax_bytes), coerce_integers: true)
    assert_equal 1000, cax_rows[0][0]
    assert_instance_of Integer, cax_rows[0][0]

    roo_bytes = Oxcel.to_bytes do |w|
      w.add_sheet("S") do |sh|
        sh.add_row(%w[A B C])
        sh.add_row(["X"])
      end
    end
    roo = Oxcel::Compat::Roo::Excelx.new(StringIO.new(roo_bytes))
    assert_equal ["X", nil, nil], roo.row(2)
    roo.close
  end

  def test_template_pass1_and_pass2_ooxml_spec_fixes
    root_rels = '<?xml version="1.0" encoding="UTF-8"?>' \
                '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' \
                '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook2.xml"/>' \
                '</Relationships>'
    ct_xml = '<?xml version="1.0" encoding="UTF-8"?>' \
             '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">' \
             '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>' \
             '<Default Extension="xml" ContentType="application/xml"/>' \
             '<Default Extension="vml" ContentType="application/vnd.openxmlformats-officedocument.vmlDrawing"/>' \
             '<Override PartName="/xl/calcChain1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.calcChain+xml"/>' \
             '</Types>'
    wb_xml = '<?xml version="1.0" encoding="UTF-8"?>' \
             '<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">' \
             '<sheets>' \
             '<sheet name="Summary" sheetId="1" r:id="rId1"/>' \
             '<sheet name="Data" sheetId="2" r:id="rId2"/>' \
             '</sheets>' \
             '<definedNames>' \
             '<definedName name="_xlnm._FilterDatabase" localSheetId="1">Data!$A$1:$B$2</definedName>' \
             '<definedName name="GrandTotal">Data!$B$3</definedName>' \
             '</definedNames>' \
             '</workbook>'
    wb_rels = '<?xml version="1.0" encoding="UTF-8"?>' \
              '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' \
              '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet%201.xml"/>' \
              '<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>' \
              '<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings2.xml"/>' \
              '<Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/calcChain" Target="calcChain1.xml"/>' \
              '</Relationships>'
    ss_xml = '<?xml version="1.0" encoding="UTF-8"?>' \
             '<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="4" uniqueCount="4">' \
             '<si><t>{{items.name}}</t></si>' \
             '<si><t>{{items.val}}</t></si>' \
             '<si><t>{{name}}</t></si>' \
             '<si><t>{{big}}</t></si>' \
             '</sst>'
    sheet1_xml = '<?xml version="1.0" encoding="UTF-8"?>' \
                 '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">' \
                 '<sheetData>' \
                 '<row r="1"><c r="A1"><f>SUM(Data!B2:B2)</f></c><c r="B1"><f t="shared" ref="B1:B2" si="0">SUM(Data!B2:C2)</f></c></row>' \
                 '<row r="2"><c r="A2"><f>Data!B3</f></c><c r="B2"><f t="shared" si="0"/></c></row>' \
                 '<row r="3"><c r="A3" t="s"><v>3</v></c><c r="B3"><f><![CDATA[Data!B3<100]]></f></c></row>' \
                 '</sheetData></worksheet>'
    sheet2_xml = '<?xml version="1.0" encoding="UTF-8"?>' \
                 '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">' \
                 '<sheetData>' \
                 '<!-- <row r="99"><c r="A99"><v>999</v></c></row> -->' \
                 '<row r="1"><c r="A1" t="inlineStr"><is><t>Name</t></is></c><c r="B1" t="inlineStr"><is><t>Val</t></is></c></row>' \
                 '<row r="2"><c r="A2" t="s"><v>0</v></c><c r="B2" t="s"><v>1</v></c><c r="C2" t="s"><v>2</v></c></row>' \
                 '<row r="3"><c r="A3" t="inlineStr"><is><t>Total</t></is></c><c r="B3"><f>SUM(Data!B2:B2)</f></c></row>' \
                 '</sheetData></worksheet>'
    sheet2_rels = '<?xml version="1.0" encoding="UTF-8"?>' \
                  '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' \
                  '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/table" Target="../tables/table1.xml"/>' \
                  '<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="../comments1.xml"/>' \
                  '<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/vmlDrawing" Target="../drawings/vmlDrawing1.vml"/>' \
                  '<Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing1.xml"/>' \
                  '</Relationships>'
    table1_xml = '<?xml version="1.0" encoding="UTF-8"?><table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" ref="A1:B2"><autoFilter ref="A1:B2"/></table>'
    comments1_xml = '<?xml version="1.0" encoding="UTF-8"?><comments xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><commentList><comment ref="A3" authorId="0"><text><t>Footer note</t></text></comment></commentList></comments>'
    vml1_xml = '<xml xmlns:x="urn:schemas-microsoft-com:office:excel"><v:shape><x:ClientData><x:Anchor>0, 0, 2, 0, 2, 0, 3, 0</x:Anchor><x:Row>2</x:Row></x:ClientData></v:shape></xml>'
    drawing1_xml = '<?xml version="1.0" encoding="UTF-8"?><xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing"><xdr:twoCellAnchor><xdr:from><xdr:col>0</xdr:col><xdr:row>2</xdr:row></xdr:from><xdr:to><xdr:col>3</xdr:col><xdr:row>4</xdr:row></xdr:to></xdr:twoCellAnchor></xdr:wsDr>'
    drawing1_rels = '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="../charts/chart1.xml"/></Relationships>'
    chart1_xml = '<?xml version="1.0" encoding="UTF-8"?><c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:f>Data!$B$2:$B$2</c:f></c:chartSpace>'

    tpl_zip = build_zip_bytes(
      "_rels/.rels" => root_rels,
      "[Content_Types].xml" => ct_xml,
      "xl/workbook2.xml" => wb_xml,
      "xl/_rels/workbook2.xml.rels" => wb_rels,
      "xl/sharedStrings2.xml" => ss_xml,
      "xl/calcChain1.xml" => "<calcChain/>",
      "xl/worksheets/sheet 1.xml" => sheet1_xml,
      "xl/worksheets/sheet2.xml" => sheet2_xml,
      "xl/worksheets/_rels/sheet2.xml.rels" => sheet2_rels,
      "xl/tables/table1.xml" => table1_xml,
      "xl/comments1.xml" => comments1_xml,
      "xl/drawings/vmlDrawing1.vml" => vml1_xml,
      "xl/drawings/drawing1.xml" => drawing1_xml,
      "xl/drawings/_rels/drawing1.xml.rels" => drawing1_rels,
      "xl/charts/chart1.xml" => chart1_xml
    )

    huge_str = "A" * 40_000
    rendered = Oxcel::Template.render_bytes(
      tpl_zip,
      {
        name: "TopLevelScalar",
        big: 10**309,
        items: [
          { name: huge_str, val: 10 },
          { name: "B", val: 20 },
          { name: "C", val: 30 }
        ]
      }
    )

    assert_valid_xlsx(rendered)
    out_wb = read_zip_entry(rendered, "xl/workbook2.xml")
    out_wb_rels = read_zip_entry(rendered, "xl/_rels/workbook2.xml.rels")
    out_ct = read_zip_entry(rendered, "[Content_Types].xml")
    out_s1 = read_zip_entry(rendered, "xl/worksheets/sheet 1.xml")
    out_s2 = read_zip_entry(rendered, "xl/worksheets/sheet2.xml")
    out_table = read_zip_entry(rendered, "xl/tables/table1.xml")
    out_comments = read_zip_entry(rendered, "xl/comments1.xml")
    out_vml = read_zip_entry(rendered, "xl/drawings/vmlDrawing1.vml")
    out_drawing = read_zip_entry(rendered, "xl/drawings/drawing1.xml")
    out_chart = read_zip_entry(rendered, "xl/charts/chart1.xml")

    assert_includes out_wb, 'fullCalcOnLoad="1"'
    assert_includes out_wb, "Data!$A$1:$B$4"
    assert_includes out_wb, "Data!$B$5"
    refute_includes out_wb_rels, "calcChain1"
    refute_includes out_ct, "calcChain1"

    assert_includes out_s1, "SUM(Data!B2:B4)"
    assert_includes out_s1, "Data!B5"
    assert_includes out_s1, "SUM(Data!B5:C5)"
    assert_includes out_s1, (10**309).to_s
    assert_includes out_s1, "Data!B5&lt;100"

    assert_includes out_s2, "TopLevelScalar"
    assert_includes out_s2, "SUM(Data!B2:B4)"
    refute_includes out_s2, "999"
    assert_includes out_s2, ("A" * 32_767)
    refute_includes out_s2, ("A" * 32_768)

    assert_includes out_table, 'ref="A1:B4"'
    assert_includes out_comments, 'ref="A5"'
    assert_includes out_vml, "<x:Row>4</x:Row>"
    assert_includes out_vml, "<x:Anchor>0, 0, 4, 0, 2, 0, 5, 0</x:Anchor>"
    assert_includes out_drawing, "<xdr:from><xdr:col>0</xdr:col><xdr:row>4</xdr:row></xdr:from>"
    assert_includes out_drawing, "<xdr:to><xdr:col>3</xdr:col><xdr:row>6</xdr:row></xdr:to>"
    assert_includes out_chart, "<c:f>Data!$B$2:$B$4</c:f>"
  end

  private

  def build_zip_bytes(entries)
    Dir.mktmpdir do |dir|
      entries.each do |rel_path, content|
        full = File.join(dir, rel_path)
        FileUtils.mkdir_p(File.dirname(full))
        File.binwrite(full, content)
      end
      out_path = File.join(dir, "built.xlsx")
      Dir.chdir(dir) do
        system("zip", "-qq", "-r", out_path, *entries.keys, exception: true)
      end
      File.binread(out_path)
    end
  end

  def read_zip_entry(zip_bytes, target_name)
    Tempfile.create(["zip_read", ".xlsx"]) do |tmp|
      tmp.binmode
      tmp.write(zip_bytes)
      tmp.flush
      Dir.mktmpdir do |dir|
        system("unzip", "-qq", tmp.path, "-d", dir, exception: true)
        File.binread(File.join(dir, target_name))
      end
    end
  end
end
