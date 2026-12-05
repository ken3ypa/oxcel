# frozen_string_literal: true

# Reproducible, isolated-subprocess benchmark comparing Speed, Peak RSS (OS maxrss),
# and Ruby Object Allocations across Oxcel, Oxcel::Resource, Caxlsx, and Roo.
#
# Usage:
#   ROWS=100000 bundle exec ruby -Ilib bench/benchmark.rb

require "fiddle"
require "json"
require "rbconfig"
require "tempfile"

ROWS = Integer(ENV.fetch("ROWS", "100000"))

def current_maxrss_mb
  libc = Fiddle.dlopen(nil)
  getrusage = Fiddle::Function.new(libc["getrusage"], [Fiddle::TYPE_INT, Fiddle::TYPE_VOIDP], Fiddle::TYPE_INT)
  buf = "\0" * 256
  getrusage.call(0, buf) # RUSAGE_SELF = 0
  # struct rusage: struct timeval ru_utime (16B), struct timeval ru_stime (16B), long ru_maxrss (8B at offset 32)
  maxrss = buf.byteslice(32, 8).unpack1("q")
  if RUBY_PLATFORM.include?("darwin")
    maxrss / (1024.0 * 1024.0) # macOS reports bytes
  else
    maxrss / 1024.0 # Linux reports KB
  end
end

if ENV["OXCEL_BENCH_CASE"]
  require "date"
  require "oxcel"

  target_path = ENV.fetch("OXCEL_BENCH_FILE")
  mode = ENV.fetch("OXCEL_BENCH_CASE")

  GC.start
  alloc_before = GC.stat(:total_allocated_objects)
  t0 = Process.clock_gettime(Process::CLOCK_MONOTONIC)

  case mode
  when "oxcel_write"
    Oxcel.write(target_path, constant_memory: true) do |wb|
      header = wb.add_style(bold: true)
      wb.add_sheet("Data") do |s|
        s.add_row(%w[id name email amount active note], style: header)
        s.stream(ROWS.times) do |i|
          [i + 1, "顧客 #{i + 1}", "user#{i + 1}@example.com", (i + 1) * 120.5, true, "メモ文字列 #{i}"]
        end
      end
    end
  when "oxcel_resource_write"
    RowItem = Struct.new(:id, :name, :email, :amount, :active, :note)
    class BenchExporter
      include Oxcel::Resource
      sheet_name "Data"
      constant_memory true
      header_style bold: true
      column :id, header: "id"
      column :name, header: "name"
      column :email, header: "email"
      column :amount, header: "amount"
      column :active, header: "active"
      column :note, header: "note"
    end
    enum = Enumerator.new do |y|
      ROWS.times { |i| y << RowItem.new(i + 1, "顧客 #{i + 1}", "user#{i + 1}@example.com", (i + 1) * 120.5, true, "メモ文字列 #{i}") }
    end
    BenchExporter.new(enum).to_file(target_path)
  when "caxlsx_write"
    require "caxlsx"
    pkg = Axlsx::Package.new
    pkg.workbook.add_worksheet(name: "Data") do |s|
      bold = s.styles.add_style(b: true)
      s.add_row(%w[id name email amount active note], style: bold)
      ROWS.times do |i|
        s.add_row([i + 1, "顧客 #{i + 1}", "user#{i + 1}@example.com", (i + 1) * 120.5, true, "メモ文字列 #{i}"])
      end
    end
    pkg.serialize(target_path)
  when "oxcel_read"
    count = 0
    Oxcel.each_row(target_path) { |_r| count += 1 }
    raise "unexpected count #{count}" unless count == ROWS + 1
  when "roo_read"
    require "roo"
    count = 0
    Roo::Excelx.new(target_path).each_row_streaming { |_r| count += 1 }
    raise "unexpected count #{count}" unless count == ROWS + 1
  else
    raise "unknown mode: #{mode}"
  end

  elapsed = Process.clock_gettime(Process::CLOCK_MONOTONIC) - t0
  allocs = GC.stat(:total_allocated_objects) - alloc_before
  puts JSON.generate(elapsed: elapsed, peak_rss_mb: current_maxrss_mb.round(1), allocs: allocs)
  exit 0
end

def run_isolated(mode, file_path)
  env = { "OXCEL_BENCH_CASE" => mode, "OXCEL_BENCH_FILE" => file_path, "ROWS" => ROWS.to_s }
  out = IO.popen([env, RbConfig.ruby, "-Ilib", __FILE__], &:read)
  raise "Benchmark #{mode} failed (status #{$?.exitstatus}): #{out}" unless $?.success?

  JSON.parse(out.lines.last, symbolize_names: true)
end

puts "=== Oxcel Isolated-Process Benchmark (#{ROWS} rows x 6 cols, #{RUBY_DESCRIPTION}) ==="

oxcel_file = Tempfile.new(["oxcel_bench", ".xlsx"])
res_file = Tempfile.new(["oxcel_res_bench", ".xlsx"])
caxlsx_file = Tempfile.new(["caxlsx_bench", ".xlsx"])

begin
  puts "\n--- WRITE (#{ROWS} rows) ---"
  w_oxcel = run_isolated("oxcel_write", oxcel_file.path)
  w_res = run_isolated("oxcel_resource_write", res_file.path)
  w_caxlsx = run_isolated("caxlsx_write", caxlsx_file.path)

  printf "Oxcel.write (constant_memory): %.3fs | Peak RSS: %6.1f MB | Allocs: %10d\n",
         w_oxcel[:elapsed], w_oxcel[:peak_rss_mb], w_oxcel[:allocs]
  printf "Oxcel::Resource (declarative): %.3fs | Peak RSS: %6.1f MB | Allocs: %10d\n",
         w_res[:elapsed], w_res[:peak_rss_mb], w_res[:allocs]
  printf "Caxlsx (pure Ruby):            %.3fs | Peak RSS: %6.1f MB | Allocs: %10d\n",
         w_caxlsx[:elapsed], w_caxlsx[:peak_rss_mb], w_caxlsx[:allocs]
  printf "=> Write speedup: %.1fx faster | Peak RSS: %.1fx lower (%.1f MB vs %.1f MB)\n",
         w_caxlsx[:elapsed] / w_oxcel[:elapsed],
         w_caxlsx[:peak_rss_mb] / w_oxcel[:peak_rss_mb],
         w_oxcel[:peak_rss_mb], w_caxlsx[:peak_rss_mb]

  puts "\n--- READ (#{ROWS} rows, true O(1) .xlsx streaming) ---"
  r_oxcel = run_isolated("oxcel_read", oxcel_file.path)
  r_roo = run_isolated("roo_read", oxcel_file.path)

  printf "Oxcel.each_row (O(1) stream):  %.3fs | Peak RSS: %6.1f MB | Allocs: %10d\n",
         r_oxcel[:elapsed], r_oxcel[:peak_rss_mb], r_oxcel[:allocs]
  printf "Roo::Excelx streaming:         %.3fs | Peak RSS: %6.1f MB | Allocs: %10d\n",
         r_roo[:elapsed], r_roo[:peak_rss_mb], r_roo[:allocs]
  printf "=> Read speedup:  %.1fx faster | Peak RSS: %.1fx lower (%.1f MB vs %.1f MB)\n",
         r_roo[:elapsed] / r_oxcel[:elapsed],
         r_roo[:peak_rss_mb] / r_oxcel[:peak_rss_mb],
         r_oxcel[:peak_rss_mb], r_roo[:peak_rss_mb]
ensure
  oxcel_file.close!
  res_file.close!
  caxlsx_file.close!
end
