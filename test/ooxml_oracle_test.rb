# frozen_string_literal: true

require "minitest/autorun"
require "oxcel"
require_relative "support/ooxml_oracle"

class OoxmlOracleTest < Minitest::Test
  include OoxmlOracle::Assertions

  def test_valid_xlsx_passes_oracle
    bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Sheet1") do |s|
        s.merge_range(0, 0, 0, 2, "Title")
        s.add_row(%w[A B C])
        s.add_row([1, 2, Oxcel.formula("=SUM(A2:B2)")])
      end
    end
    assert_valid_xlsx(bytes)
  end

  def test_detects_malformed_xml
    base = valid_sample_bytes
    broken = patch_zip(base, "xl/worksheets/sheet1.xml", "<worksheet><unclosed>")
    errors = OoxmlOracle.validate(broken)
    assert errors.any? { |e| e.include?("Malformed XML") }, errors.inspect
  end

  def test_detects_broken_rels_target
    base = valid_sample_bytes
    rels = <<~XML
      <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
      <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
        <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/missing.xml"/>
      </Relationships>
    XML
    broken = patch_zip(base, "xl/_rels/workbook.xml.rels", rels)
    errors = OoxmlOracle.validate(broken)
    assert errors.any? { |e| e.include?("resolves to missing part") }, errors.inspect
  end

  def test_detects_uncovered_content_type
    base = valid_sample_bytes
    broken = patch_zip(base, "xl/custom.bin", "hello")
    errors = OoxmlOracle.validate(broken)
    assert errors.any? { |e| e.include?("not covered by [Content_Types].xml") }, errors.inspect
  end

  def test_detects_non_ascending_rows_and_cells_and_overlapping_merges
    base = valid_sample_bytes
    ws = <<~XML
      <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
      <worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
        <dimension ref="A1:A1"/>
        <sheetData>
          <row r="2"><c r="B2"><v>1</v></c><c r="A2"><v>2</v></c></row>
          <row r="1"><c r="A3"><v>3</v></c></row>
        </sheetData>
        <mergeCells count="3">
          <mergeCell ref="A1:B2"/>
          <mergeCell ref="B2:C3"/>
        </mergeCells>
      </worksheet>
    XML
    broken = patch_zip(base, "xl/worksheets/sheet1.xml", ws)
    errors = OoxmlOracle.validate(broken)
    assert errors.any? { |e| e.include?("Row numbers not strictly ascending") }, errors.inspect
    assert errors.any? { |e| e.include?("Cell columns in row 2 not strictly ascending") }, errors.inspect
    assert errors.any? { |e| e.include?("does not match parent <row r='1'>") }, errors.inspect
    assert errors.any? { |e| e.include?("<dimension ref='A1:A1'> does not cover all cells") }, errors.inspect
    assert errors.any? { |e| e.include?("Overlapping mergeCells") }, errors.inspect
    assert errors.any? { |e| e.include?("<mergeCells count='3'> does not match") }, errors.inspect
  end

  def test_detects_worksheet_element_order_violation
    base = valid_sample_bytes
    ws = <<~XML
      <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
      <worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
        <mergeCells count="1"><mergeCell ref="A1:B1"/></mergeCells>
        <sheetData>
          <row r="1"><c r="A1"><v>1</v></c></row>
        </sheetData>
      </worksheet>
    XML
    broken = patch_zip(base, "xl/worksheets/sheet1.xml", ws)
    errors = OoxmlOracle.validate(broken)
    assert errors.any? { |e| e.include?("violating OOXML schema element order") }, errors.inspect
  end

  def test_detects_table_column_count_mismatch
    base = valid_sample_bytes
    table_xml = <<~XML
      <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
      <table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="1" name="Table1" displayName="Table1" ref="A1:C3">
        <tableColumns count="2">
          <tableColumn id="1" name="Col1"/>
          <tableColumn id="2" name="Col2"/>
        </tableColumns>
      </table>
    XML
    ws_rels = <<~XML
      <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
      <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
        <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/table" Target="../tables/table1.xml"/>
      </Relationships>
    XML
    ws_xml = <<~XML
      <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
      <worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
        <sheetData>
          <row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>2</v></c><c r="C1"><v>3</v></c></row>
        </sheetData>
        <tableParts count="1"><tablePart r:id="rId1"/></tableParts>
      </worksheet>
    XML
    entries = OoxmlOracle.extract_zip_entries(base, [])
    entries["xl/worksheets/sheet1.xml"] = ws_xml
    entries["xl/worksheets/_rels/sheet1.xml.rels"] = ws_rels
    entries["xl/tables/table1.xml"] = table_xml
    broken = build_zip(entries)
    errors = OoxmlOracle.validate(broken)
    assert errors.any? { |e| e.include?("<tableColumns> count (2) does not match ref 'A1:C3' width (3)") }, errors.inspect
  end

  private

  def valid_sample_bytes
    Oxcel.to_bytes do |wb|
      wb.add_sheet("Sheet1") { |s| s.add_row([1, 2]) }
    end
  end

  def patch_zip(bytes, name, content)
    entries = OoxmlOracle.extract_zip_entries(bytes, [])
    entries[name] = content
    build_zip(entries)
  end

  def build_zip(entries)
    Dir.mktmpdir do |dir|
      entries.each do |name, data|
        full = File.join(dir, name)
        FileUtils.mkdir_p(File.dirname(full))
        File.binwrite(full, data)
      end
      out_path = File.join(dir, "__out.xlsx")
      Dir.chdir(dir) do
        system("zip", "-qq", "-r", out_path, *entries.keys, exception: true)
      end
      File.binread(out_path)
    end
  end
end
