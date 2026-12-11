#!/usr/bin/env ruby
# frozen_string_literal: true

require "csv"
require "date"
require "open3"
require "tmpdir"
require "oxcel"
require_relative "../test/support/ooxml_oracle"

def run_soffice(profile_dir, format, out_dir, in_path)
  cmd = [
    "soffice",
    "-env:UserInstallation=file://#{profile_dir}",
    "--headless",
    "--norestore",
    "--convert-to", format,
    "--outdir", out_dir,
    in_path
  ]
  stdout, stderr, status = Open3.capture3(*cmd)
  unless status.success?
    raise "soffice --convert-to #{format} failed (exit #{status.exitstatus}): #{stdout} #{stderr}"
  end
end

def run_soffice_roundtrip(label, bytes, expected_sheet, expected_checks, expected_csv_checks: nil)
  errors = OoxmlOracle.validate(bytes)
  raise "#{label}: input failed OoxmlOracle: #{errors.join('; ')}" unless errors.empty?

  Dir.mktmpdir("oxcel_lo_") do |dir|
    in_path = File.join(dir, "#{label}.xlsx")
    out_dir = File.join(dir, "out")
    profile_dir = File.join(dir, "profile")
    Dir.mkdir(out_dir)
    Dir.mkdir(profile_dir)
    File.binwrite(in_path, bytes)

    run_soffice(profile_dir, "xlsx", out_dir, in_path)
    out_path = File.join(out_dir, "#{label}.xlsx")
    raise "#{label}: converted file not found at #{out_path}" unless File.exist?(out_path)

    out_bytes = File.binread(out_path)
    Oxcel.open_bytes(out_bytes) do |reader|
      rows = reader.read(expected_sheet, coerce_integers: true)
      formulas = reader.formulas(expected_sheet)
      merges = reader.merged_regions(expected_sheet)
      expected_checks.call(rows, formulas, merges)
    end

    if expected_csv_checks
      run_soffice(profile_dir, "csv", out_dir, in_path)
      csv_path = File.join(out_dir, "#{label}.csv")
      raise "#{label}: evaluated CSV not found at #{csv_path}" unless File.exist?(csv_path)

      csv_rows = CSV.read(csv_path)
      expected_csv_checks.call(csv_rows)
    end
  end

  puts "PASS: LibreOffice roundtrip + recalc [#{label}]"
end

styled_bytes = Oxcel.to_bytes(constant_memory: false) do |wb|
  hdr = wb.add_style(bold: true, bg_color: "#1F4E78", font_color: "#FFFFFF")
  wb.add_sheet("Report") do |s|
    s.merge_range(0, 0, 0, 2, "月次レポート", style: hdr)
    s.add_row(%w[商品名 金額 日付], style: hdr)
    s.add_row(["コーヒー豆", 1200, Date.new(2026, 12, 12)])
    s.add_row(["合計", Oxcel.formula("=SUM(B3:B3)"), nil])
  end
end

run_soffice_roundtrip(
  "styled",
  styled_bytes,
  "Report",
  lambda { |rows, formulas, merges|
    raise "Unexpected title: #{rows[0].inspect}" unless rows[0][0] == "月次レポート"
    raise "Unexpected item row: #{rows[2].inspect}" unless rows[2][0] == "コーヒー豆" && rows[2][1] == 1200
    raise "Unexpected date: #{rows[2][2].inspect}" unless rows[2][2] == Date.new(2026, 12, 12)
    raise "Unexpected formula: #{formulas.inspect}" unless ["SUM(B3:B3)", "SUM(B3)"].include?(formulas[[3, 1]])
    raise "Unexpected merges: #{merges.inspect}" unless merges == [[0, 0, 0, 2]]
  },
  expected_csv_checks: lambda { |csv_rows|
    raise "Recalc mismatch in styled CSV: #{csv_rows.inspect}" unless csv_rows[3][1] == "1200"
  }
)

cm_bytes = Oxcel.to_bytes(constant_memory: true) do |wb|
  wb.add_sheet("Stream") do |s|
    s.add_row(%w[ID Name Active])
    s.add_row([1, "Alice", true])
    s.add_row([2, "Bob", false])
  end
end

run_soffice_roundtrip(
  "constant_memory",
  cm_bytes,
  "Stream",
  lambda { |rows, _formulas, _merges|
    raise "Unexpected CM rows: #{rows.inspect}" unless rows == [%w[ID Name Active], [1, "Alice", true], [2, "Bob", false]]
  }
)

tmpl_bytes = Oxcel.to_bytes(constant_memory: false) do |wb|
  wb.add_sheet("Invoice") do |s|
    s.merge_range(0, 0, 0, 2, "{{title}}")
    s.add_row(%w[Item Qty Price])
    s.add_row(["{{items.name}}", "{{items.qty}}", "{{items.price}}"])
    s.add_row(["Total", Oxcel.formula("=SUM(B3:B3)"), Oxcel.formula("=SUM(C3:C3)")])
  end
end

rendered_bytes = Oxcel::Template.render_bytes(
  tmpl_bytes,
  {
    title: "請求書 #2026-01",
    items: [
      { name: "Plan A", qty: 2, price: 1000 },
      { name: "Plan B", qty: 3, price: 2500 }
    ]
  }
)

run_soffice_roundtrip(
  "template_render",
  rendered_bytes,
  "Invoice",
  lambda { |rows, formulas, merges|
    raise "Unexpected title: #{rows[0].inspect}" unless rows[0][0] == "請求書 #2026-01"
    raise "Unexpected row 2: #{rows[2].inspect}" unless rows[2] == ["Plan A", 2, 1000]
    raise "Unexpected row 3: #{rows[3].inspect}" unless rows[3] == ["Plan B", 3, 2500]
    raise "Unexpected formulas: #{formulas.inspect}" unless formulas[[4, 1]] == "SUM(B3:B4)" && formulas[[4, 2]] == "SUM(C3:C4)"
    raise "Unexpected merges: #{merges.inspect}" unless merges == [[0, 0, 0, 2]]
  },
  expected_csv_checks: lambda { |csv_rows|
    raise "Recalc mismatch in template_render CSV: #{csv_rows.inspect}" unless csv_rows[4][1] == "5" && csv_rows[4][2] == "3500"
  }
)

multi_tmpl = Oxcel.to_bytes(constant_memory: false) do |wb|
  wb.add_sheet("Summary") do |s|
    s.add_row(["TotalAmount", Oxcel.formula("=SUM('Sales, 2026'!B2:B2)")])
    s.add_row(["FirstDouble", Oxcel.formula("='Sales, 2026'!B2*2")])
  end
  wb.add_sheet("Sales, 2026") do |s|
    s.add_row(%w[Item Amount])
    s.add_row(["{{items.name}}", "{{items.amount}}"])
  end
end

multi_rendered = Oxcel::Template.render_bytes(
  multi_tmpl,
  {
    items: [
      { name: "A", amount: 100 },
      { name: "B", amount: 200 },
      { name: "C", amount: 300 }
    ]
  }
)

run_soffice_roundtrip(
  "multisheet_template",
  multi_rendered,
  "Summary",
  lambda { |_rows, formulas, _merges|
    raise "Unexpected multisheet SUM: #{formulas.inspect}" unless formulas[[0, 1]] == "SUM('Sales, 2026'!B2:B4)"
    raise "Unexpected multisheet single: #{formulas.inspect}" unless formulas[[1, 1]] == "'Sales, 2026'!B2*2"
  },
  expected_csv_checks: lambda { |csv_rows|
    raise "Recalc mismatch in multisheet CSV: #{csv_rows.inspect}" unless csv_rows[0][1] == "600" && csv_rows[1][1] == "200"
  }
)

puts "All LibreOffice roundtrip and formula recalculation checks passed."
