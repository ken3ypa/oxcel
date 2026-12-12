# frozen_string_literal: true

# Reproducible, isolated-subprocess benchmark comparing Speed, Peak RSS (OS maxrss),
# and Ruby Object Allocations across Oxcel and major Ruby Excel gems.
#
# Usage:
#   ROWS=100000 bundle exec ruby -Ilib bench/benchmark.rb
#   ROWS=100000 BUNDLE_GEMFILE=bench/Gemfile bundle exec ruby -Ilib bench/benchmark.rb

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
  maxrss = buf.byteslice(32, 8).unpack1("q")
  if RUBY_PLATFORM.include?("darwin")
    maxrss / (1024.0 * 1024.0)
  else
    maxrss / 1024.0
  end
end

def gem_version_of(name)
  Gem.loaded_specs[name]&.version&.to_s || "unknown"
end

if ENV["OXCEL_BENCH_CASE"]
  require "date"
  require "oxcel"

  target_path = ENV.fetch("OXCEL_BENCH_FILE")
  mode = ENV.fetch("OXCEL_BENCH_CASE")

  GC.start
  alloc_before = GC.stat(:total_allocated_objects)
  t0 = Process.clock_gettime(Process::CLOCK_MONOTONIC)
  version = nil

  case mode
  when "oxcel_write"
    version = Oxcel::VERSION
    Oxcel.write(target_path, constant_memory: true) do |wb|
      header = wb.add_style(bold: true)
      wb.add_sheet("Data") do |s|
        s.add_row(%w[id name email amount active note], style: header)
        s.stream(ROWS.times) do |i|
          [i + 1, "顧客 #{i + 1}", "user#{i + 1}@example.com", (i + 1) * 120.5, true, "メモ文字列 #{i}"]
        end
      end
    end
  when "oxcel_exporter_write"
    version = Oxcel::VERSION
    RowItem = Struct.new(:id, :name, :email, :amount, :active, :note)
    class BenchExporter
      include Oxcel::Exporter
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
  when "fast_excel_write"
    require "fast_excel"
    version = gem_version_of("fast_excel")
    wb = FastExcel.open(target_path, constant_memory: true)
    bold = wb.bold_format
    ws = wb.add_worksheet("Data")
    ws.append_row(%w[id name email amount active note], bold)
    ROWS.times do |i|
      ws.append_row([i + 1, "顧客 #{i + 1}", "user#{i + 1}@example.com", (i + 1) * 120.5, true, "メモ文字列 #{i}"])
    end
    wb.close
  when "caxlsx_write"
    require "caxlsx"
    version = gem_version_of("caxlsx")
    pkg = Axlsx::Package.new
    pkg.workbook.add_worksheet(name: "Data") do |s|
      bold = s.styles.add_style(b: true)
      s.add_row(%w[id name email amount active note], style: bold)
      ROWS.times do |i|
        s.add_row([i + 1, "顧客 #{i + 1}", "user#{i + 1}@example.com", (i + 1) * 120.5, true, "メモ文字列 #{i}"])
      end
    end
    pkg.serialize(target_path)
  when "write_xlsx_write"
    require "write_xlsx"
    version = gem_version_of("write_xlsx")
    wb = WriteXLSX.new(target_path)
    bold = wb.add_format(bold: 1)
    ws = wb.add_worksheet("Data")
    ws.write_row(0, 0, %w[id name email amount active note], bold)
    ROWS.times do |i|
      ws.write_row(i + 1, 0, [i + 1, "顧客 #{i + 1}", "user#{i + 1}@example.com", (i + 1) * 120.5, true, "メモ文字列 #{i}"])
    end
    wb.close
  when "xlsxtream_write"
    require "xlsxtream"
    version = gem_version_of("xlsxtream")
    Xlsxtream::Workbook.open(target_path) do |xlsx|
      xlsx.write_worksheet("Data") do |sheet|
        sheet << %w[id name email amount active note]
        ROWS.times do |i|
          sheet << [i + 1, "顧客 #{i + 1}", "user#{i + 1}@example.com", (i + 1) * 120.5, true, "メモ文字列 #{i}"]
        end
      end
    end
  when "rubyxl_write"
    require "rubyXL"
    require "rubyXL/convenience_methods"
    version = gem_version_of("rubyXL")
    wb = RubyXL::Workbook.new
    ws = wb[0]
    ws.sheet_name = "Data"
    %w[id name email amount active note].each_with_index do |h, col|
      cell = ws.add_cell(0, col, h)
      cell.change_font_bold(true)
    end
    ROWS.times do |i|
      row_idx = i + 1
      ws.add_cell(row_idx, 0, i + 1)
      ws.add_cell(row_idx, 1, "顧客 #{i + 1}")
      ws.add_cell(row_idx, 2, "user#{i + 1}@example.com")
      ws.add_cell(row_idx, 3, (i + 1) * 120.5)
      ws.add_cell(row_idx, 4, true)
      ws.add_cell(row_idx, 5, "メモ文字列 #{i}")
    end
    wb.write(target_path)
  when "oxcel_read"
    version = Oxcel::VERSION
    count = 0
    Oxcel.each_row(target_path) { |_r| count += 1 }
    raise "unexpected count #{count}" unless count == ROWS + 1
  when "creek_read"
    require "creek"
    version = gem_version_of("creek")
    count = 0
    Creek::Book.new(target_path).sheets[0].simple_rows.each { |_r| count += 1 }
    raise "unexpected count #{count}" unless count == ROWS + 1
  when "simple_xlsx_reader_read"
    require "simple_xlsx_reader"
    version = gem_version_of("simple_xlsx_reader")
    count = 0
    SimpleXlsxReader.open(target_path).sheets.first.rows.each { |_r| count += 1 }
    raise "unexpected count #{count}" unless count == ROWS + 1
  when "roo_read"
    require "roo"
    version = gem_version_of("roo")
    count = 0
    Roo::Excelx.new(target_path).each_row_streaming { |_r| count += 1 }
    raise "unexpected count #{count}" unless count == ROWS + 1
  when "rubyxl_read"
    require "rubyXL"
    version = gem_version_of("rubyXL")
    count = 0
    RubyXL::Parser.parse(target_path)[0].each { |_r| count += 1 }
    raise "unexpected count #{count}" unless count == ROWS + 1
  else
    raise "unknown mode: #{mode}"
  end

  elapsed = Process.clock_gettime(Process::CLOCK_MONOTONIC) - t0
  allocs = GC.stat(:total_allocated_objects) - alloc_before
  puts JSON.generate(version: version, elapsed: elapsed, peak_rss_mb: current_maxrss_mb.round(1), allocs: allocs)
  exit 0
end

def gem_available?(require_name)
  return true if require_name.nil?

  require require_name
  true
rescue LoadError
  false
end

def run_isolated(mode, file_path)
  env = { "OXCEL_BENCH_CASE" => mode, "OXCEL_BENCH_FILE" => file_path, "ROWS" => ROWS.to_s }
  out = IO.popen([env, RbConfig.ruby, "-Ilib", __FILE__], &:read)
  raise "Benchmark #{mode} failed (status #{$?.exitstatus}): #{out}" unless $?.success?

  JSON.parse(out.lines.last, symbolize_names: true)
end

WRITE_CASES = [
  ["oxcel_write", "Oxcel.write (constant_memory)", nil],
  ["oxcel_exporter_write", "Oxcel::Exporter (declarative)", nil],
  ["fast_excel_write", "fast_excel (constant_memory)", "fast_excel"],
  ["xlsxtream_write", "xlsxtream (streaming)", "xlsxtream"],
  ["caxlsx_write", "caxlsx", "caxlsx"],
  ["write_xlsx_write", "write_xlsx", "write_xlsx"],
  ["rubyxl_write", "rubyXL", "rubyXL"]
].freeze

READ_CASES = [
  ["oxcel_read", "Oxcel.each_row (XLSX stream)", nil],
  ["creek_read", "creek (simple_rows)", "creek"],
  ["simple_xlsx_reader_read", "simple_xlsx_reader", "simple_xlsx_reader"],
  ["roo_read", "roo (each_row_streaming)", "roo"],
  ["rubyxl_read", "rubyXL (Parser.parse)", "rubyXL"]
].freeze

puts "=== Oxcel Isolated-Process Benchmark (#{ROWS} rows x 6 cols, #{RUBY_DESCRIPTION}) ==="

oxcel_file = Tempfile.new(["oxcel_bench", ".xlsx"])
temp_files = [oxcel_file]

begin
  puts "\n--- WRITE (#{ROWS} rows) ---"
  write_results = {}
  WRITE_CASES.each do |mode, label, req|
    next unless gem_available?(req)

    file = mode == "oxcel_write" ? oxcel_file : Tempfile.new([mode, ".xlsx"]).tap { |f| temp_files << f }
    res = run_isolated(mode, file.path)
    write_results[mode] = res
    printf "%-32s %-8s %6.3fs | Peak RSS: %6.1f MB | Allocs: %10d\n",
           label, "(#{res[:version]})", res[:elapsed], res[:peak_rss_mb], res[:allocs]
  end

  puts "\n--- READ (#{ROWS} rows) ---"
  read_results = {}
  READ_CASES.each do |mode, label, req|
    next unless gem_available?(req)

    res = run_isolated(mode, oxcel_file.path)
    read_results[mode] = res
    printf "%-32s %-8s %6.3fs | Peak RSS: %6.1f MB | Allocs: %10d\n",
           label, "(#{res[:version]})", res[:elapsed], res[:peak_rss_mb], res[:allocs]
  end
ensure
  temp_files.each(&:close!)
end
