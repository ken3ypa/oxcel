# frozen_string_literal: true

require "json"
require "rexml/document"
require "tempfile"
require "oxcel"
require_relative "../test/support/ooxml_oracle"

ROWS = Integer(ENV.fetch("ROWS", "100000"))
JSON_OUTPUT = ENV["JSON"] == "1"

SPECIAL_XSTRINGS = ["_x0041_", "_x005F_x0041_", "_x000D_", "_x0000_"].freeze
CR_STRINGS = ["line1\r\nline2", "cr\ronly", "mixed\r\n\rand\n"].freeze
LARGE_INTEGERS = [9_007_199_254_740_993, -9_007_199_254_740_993, 1_234_567_890_123_456_789].freeze
OVERLONG_ASCII = ("a" * 32_768).freeze
OVERLONG_EMOJI = ("😀" * 16_384).freeze
FORMULA_PAYLOADS = ["=SUM(A1:A2)", "+1+1", "-1+1", "@SUM(1,2)"].freeze

def available_gem?(req_name)
  require req_name
  true
rescue LoadError
  false
end

def read_with_oxcel(path)
  Oxcel.read(path, coerce_integers: true)
end

def inspect_first_row_xml(path)
  errors = []
  entries = OoxmlOracle.extract_zip_entries(File.binread(path), errors)
  return nil unless errors.empty?

  lower_map = entries.keys.each_with_object({}) { |k, acc| acc[k.downcase] = k }

  shared_strings = []
  if (sst_key = lower_map["xl/sharedstrings.xml"])
    sst_doc = REXML::Document.new(entries[sst_key])
    sst_doc.elements.each("//si") do |si|
      parts = []
      si.elements.each(".//t") { |t| parts << (t.text || "") }
      shared_strings << parts.join
    end
  end

  quote_prefix_xfs = {}
  if (styles_key = lower_map["xl/styles.xml"])
    styles_doc = REXML::Document.new(entries[styles_key])
    styles_doc.elements.each("//cellXfs/xf") do |xf|
      idx = quote_prefix_xfs.size
      quote_prefix_xfs[idx] = (xf.attributes["quotePrefix"] == "1")
    end
  end

  ws_key = lower_map["xl/worksheets/sheet1.xml"] ||
           entries.keys.find { |k| k.downcase.start_with?("xl/worksheets/sheet") && k.downcase.end_with?(".xml") }
  return nil unless ws_key

  ws_doc = REXML::Document.new(entries[ws_key])
  first_row = ws_doc.elements["//sheetData/row"]
  return [] unless first_row

  cells = []
  first_row.elements.each("c") do |c|
    type = c.attributes["t"]
    style_attr = c.attributes["s"]
    raw_v = c.elements["v"]&.text
    resolved_text = case type
                    when "s"
                      raw_v ? shared_strings[raw_v.to_i] : nil
                    when "inlineStr"
                      parts = []
                      c.elements.each("is//t") { |t| parts << (t.text || "") }
                      parts.join
                    else
                      raw_v
                    end
    cells << {
      type: type,
      has_formula: !c.elements["f"].nil?,
      quote_prefix: style_attr ? !!quote_prefix_xfs[style_attr.to_i] : false,
      raw_v: raw_v,
      resolved_text: resolved_text
    }
  end
  cells
end

def write_rows_with_gem(gem_key, path, rows)
  case gem_key
  when :oxcel_default
    Oxcel.write(path, constant_memory: true) do |wb|
      wb.add_sheet("Data") { |s| rows.each { |r| s.add_row(r) } }
    end
  when :oxcel_safe
    Oxcel.write(
      path,
      constant_memory: true,
      escape_formulas: true,
      large_integers: :string,
      on_truncate: :raise
    ) do |wb|
      wb.add_sheet("Data") { |s| rows.each { |r| s.add_row(r) } }
    end
  when :fast_excel
    wb = FastExcel.open(path, constant_memory: true)
    ws = wb.add_worksheet("Data")
    rows.each { |r| ws.append_row(r) }
    wb.close
  when :caxlsx
    pkg = Axlsx::Package.new
    pkg.workbook.add_worksheet(name: "Data") do |s|
      rows.each { |r| s.add_row(r) }
    end
    pkg.serialize(path)
  when :write_xlsx
    wb = WriteXLSX.new(path)
    ws = wb.add_worksheet("Data")
    rows.each_with_index { |r, idx| ws.write_row(idx, 0, r) }
    wb.close
  when :rubyxl
    wb = RubyXL::Workbook.new
    ws = wb[0]
    ws.sheet_name = "Data"
    rows.each_with_index do |r, r_idx|
      r.each_with_index { |val, c_idx| ws.add_cell(r_idx, c_idx, val) }
    end
    wb.write(path)
  end
end

def with_tmp_xlsx
  tmp = Tempfile.new(["oxcel_correctness", ".xlsx"])
  path = tmp.path
  tmp.close
  yield path
ensure
  tmp&.unlink
end

def check_xstrings(gem_key)
  with_tmp_xlsx do |path|
    write_rows_with_gem(gem_key, path, [SPECIAL_XSTRINGS])
    got = read_with_oxcel(path).first
    got == SPECIAL_XSTRINGS ? "PASS" : "FAIL"
  end
rescue StandardError
  "FAIL"
end

def check_cr_preservation(gem_key)
  with_tmp_xlsx do |path|
    write_rows_with_gem(gem_key, path, [CR_STRINGS])
    got = read_with_oxcel(path).first
    got == CR_STRINGS ? "PASS" : "FAIL"
  end
rescue StandardError
  "FAIL"
end

def check_large_integers(gem_key)
  with_tmp_xlsx do |path|
    write_rows_with_gem(gem_key, path, [LARGE_INTEGERS])
    got = read_with_oxcel(path).first
    xml_cells = inspect_first_row_xml(path)
    expected_str = LARGE_INTEGERS.map(&:to_s)
    exact_match = got == LARGE_INTEGERS || got == expected_str
    if exact_match
      all_string_xml = xml_cells && xml_cells.size == expected_str.size &&
                       xml_cells.all? { |c| %w[s inlineStr str].include?(c[:type]) }
      all_string_xml ? "PASS (string)" : "PASS"
    elsif xml_cells && xml_cells.map { |c| c[:raw_v] } == expected_str
      "WARN (xml exact, f64 rounded)"
    else
      "FAIL (rounded)"
    end
  end
rescue Oxcel::DataLossError
  "GUARD (raise)"
rescue StandardError => e
  "ERR (#{e.class})"
end

def check_truncation(gem_key)
  with_tmp_xlsx do |path|
    write_rows_with_gem(gem_key, path, [[OVERLONG_ASCII, OVERLONG_EMOJI]])
    got = read_with_oxcel(path).first
    a, b = got
    valid_a = a.is_a?(String) && a.encode("UTF-16LE").bytesize / 2 <= 32_767
    valid_b = b.is_a?(String) && b.valid_encoding? && b.encode("UTF-16LE").bytesize / 2 <= 32_767
    if valid_a && valid_b
      "TRUNCATE (silent)"
    else
      "FAIL (invalid)"
    end
  end
rescue Oxcel::DataLossError
  "GUARD (raise)"
rescue StandardError => e
  "GUARD (#{e.class})"
end

def check_formula_escaping(gem_key)
  with_tmp_xlsx do |path|
    write_rows_with_gem(gem_key, path, [FORMULA_PAYLOADS])
    got = read_with_oxcel(path).first
    xml_cells = inspect_first_row_xml(path)
    if xml_cells && xml_cells.any? { |c| c[:has_formula] }
      "FAIL (formula)"
    elsif got == FORMULA_PAYLOADS.map { |s| "'#{s}" }
      "PASS (apostrophe)"
    elsif xml_cells && xml_cells.size == FORMULA_PAYLOADS.size && xml_cells.all? { |c| c[:quote_prefix] }
      "PASS (quotePrefix)"
    else
      "NO (unescaped)"
    end
  end
rescue StandardError
  "FAIL"
end

def check_bulk_roundtrip(gem_key)
  with_tmp_xlsx do |path|
    case gem_key
    when :oxcel_default, :oxcel_safe
      opts = gem_key == :oxcel_safe ? { large_integers: :string, on_truncate: :raise } : {}
      Oxcel.write(path, constant_memory: true, **opts) do |wb|
        wb.add_sheet("Data") do |s|
          s.stream(ROWS.times) do |i|
            [i + 1, "顧客_#{i + 1}", (i + 1) * 1.25, i.even?]
          end
        end
      end
    else
      rows = Array.new(ROWS) { |i| [i + 1, "顧客_#{i + 1}", (i + 1) * 1.25, i.even?] }
      write_rows_with_gem(gem_key, path, rows)
    end

    count = 0
    ok = true
    Oxcel.each_row(path, coerce_integers: true) do |row|
      expected = [count + 1, "顧客_#{count + 1}", (count + 1) * 1.25, count.even?]
      if row != expected
        ok = false
        break
      end
      count += 1
    end
    ok && count == ROWS ? "PASS (#{ROWS})" : "FAIL (#{count}/#{ROWS})"
  end
rescue StandardError => e
  "FAIL (#{e.class})"
end

targets = [
  [:oxcel_default, "oxcel (default)", true],
  [:oxcel_safe, "oxcel (safe/strict)", true],
  [:fast_excel, "fast_excel", available_gem?("fast_excel")],
  [:caxlsx, "caxlsx", available_gem?("caxlsx")],
  [:write_xlsx, "write_xlsx", available_gem?("write_xlsx")],
  [:rubyxl, "rubyXL", available_gem?("rubyXL")]
]

results = targets.map do |key, label, installed|
  if installed
    {
      gem: label,
      xstring: check_xstrings(key),
      cr: check_cr_preservation(key),
      large_int: check_large_integers(key),
      truncate: check_truncation(key),
      formula_escape: check_formula_escaping(key),
      bulk_roundtrip: check_bulk_roundtrip(key)
    }
  else
    {
      gem: label,
      xstring: "SKIP",
      cr: "SKIP",
      large_int: "SKIP",
      truncate: "SKIP",
      formula_escape: "SKIP",
      bulk_roundtrip: "SKIP"
    }
  end
end

if JSON_OUTPUT
  puts JSON.pretty_generate({ rows: ROWS, results: results })
else
  puts "| Gem | `_xHHHH_` | `\\r` / `\\r\\n` | `> 2^53` Int | `> 32,767` UTF-16 | Formula Escape | #{ROWS}-Row Roundtrip |"
  puts "|---|---|---|---|---|---|---|"
  results.each do |r|
    puts "| #{r[:gem]} | #{r[:xstring]} | #{r[:cr]} | #{r[:large_int]} | #{r[:truncate]} | #{r[:formula_escape]} | #{r[:bulk_roundtrip]} |"
  end
end
