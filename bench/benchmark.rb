# frozen_string_literal: true

require "tempfile"
require "oxcel"
require "roo"
require "caxlsx"

ROWS = Integer(ENV.fetch("ROWS", "20000"))

def measure
  GC.start
  alloc_before = GC.stat(:total_allocated_objects)
  t0 = Process.clock_gettime(Process::CLOCK_MONOTONIC)
  yield
  elapsed = Process.clock_gettime(Process::CLOCK_MONOTONIC) - t0
  alloc_delta = GC.stat(:total_allocated_objects) - alloc_before
  [elapsed, alloc_delta]
end

puts "=== Oxcel vs Caxlsx / Roo Benchmark (#{ROWS} rows x 6 cols) ==="

oxcel_file = Tempfile.new(["oxcel_bench", ".xlsx"])
caxlsx_file = Tempfile.new(["caxlsx_bench", ".xlsx"])

begin
  # 1. WRITE benchmark
  puts "\n--- WRITE (#{ROWS} rows) ---"
  t_oxcel_w, alloc_oxcel_w = measure do
    Oxcel.write(oxcel_file.path, constant_memory: true) do |wb|
      header = wb.add_style(bold: true)
      wb.add_sheet("Data") do |s|
        s.add_row(%w[id name email amount status note], style: header)
        ROWS.times do |i|
          s.add_row([i + 1, "顧客 #{i + 1}", "user#{i + 1}@example.com", (i + 1) * 120.5, true, "メモ文字列 #{i}"])
        end
      end
    end
  end
  printf "Oxcel (constant_memory): %.3fs | Ruby allocs: %10d | file: %.1f KB\n",
         t_oxcel_w, alloc_oxcel_w, File.size(oxcel_file.path) / 1024.0

  t_caxlsx_w, alloc_caxlsx_w = measure do
    pkg = Axlsx::Package.new
    pkg.workbook.add_worksheet(name: "Data") do |s|
      bold = s.styles.add_style(b: true)
      s.add_row(%w[id name email amount status note], style: bold)
      ROWS.times do |i|
        s.add_row([i + 1, "顧客 #{i + 1}", "user#{i + 1}@example.com", (i + 1) * 120.5, true, "メモ文字列 #{i}"])
      end
    end
    pkg.serialize(caxlsx_file.path)
  end
  printf "Caxlsx (pure Ruby):      %.3fs | Ruby allocs: %10d | file: %.1f KB\n",
         t_caxlsx_w, alloc_caxlsx_w, File.size(caxlsx_file.path) / 1024.0
  printf "=> Write speedup: %.1fx faster | %.1fx fewer Ruby allocations\n",
         t_caxlsx_w / t_oxcel_w, alloc_caxlsx_w.to_f / alloc_oxcel_w

  # 2. READ benchmark (reading the same oxcel_file)
  puts "\n--- READ (#{ROWS} rows) ---"
  oxcel_count = 0
  t_oxcel_r, alloc_oxcel_r = measure do
    Oxcel.each_row(oxcel_file.path) { |_r| oxcel_count += 1 }
  end
  printf "Oxcel.each_row:          %.3fs | rows=%d | Ruby allocs: %10d\n",
         t_oxcel_r, oxcel_count, alloc_oxcel_r

  roo_count = 0
  t_roo_r, alloc_roo_r = measure do
    xlsx = Roo::Excelx.new(oxcel_file.path)
    xlsx.each_row_streaming { |_r| roo_count += 1 }
  end
  printf "Roo::Excelx streaming:   %.3fs | rows=%d | Ruby allocs: %10d\n",
         t_roo_r, roo_count, alloc_roo_r
  printf "=> Read speedup:  %.1fx faster | %.1fx fewer Ruby allocations\n",
         t_roo_r / t_oxcel_r, alloc_roo_r.to_f / alloc_oxcel_r
ensure
  oxcel_file.close!
  caxlsx_file.close!
end
