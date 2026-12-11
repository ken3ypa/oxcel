# frozen_string_literal: true

require "minitest/autorun"
require "date"
require "stringio"
require "tempfile"
require "oxcel"
require "oxcel/compat/caxlsx"
require "oxcel/compat/roo"
require_relative "support/ooxml_oracle"

class CrossPathDifferentialTest < Minitest::Test
  include OoxmlOracle::Assertions

  def test_reader_three_paths_agree_on_randomized_workbooks
    rng = Random.new(0xD1FF_2026)
    iters = (ENV["OXCEL_DIFF_ITERS"] || 20).to_i

    iters.times do |iter|
      constant_memory = iter.even?
      row_count = rng.rand(2..12)
      col_count = rng.rand(2..7)
      has_merges = !constant_memory && (iter % 3 != 0)

      grid = Array.new(row_count) do |r|
        if r > 0 && rng.rand(6) == 0
          []
        else
          Array.new(col_count) do |c|
            random_cell_value(rng, r, c)
          end
        end
      end

      merges = []
      if has_merges && row_count >= 3 && col_count >= 3
        merges << [0, 0, 0, 1]
        grid[0] = Array.new(col_count) if grid[0].empty?
        grid[0][0] = "MergedHeader_#{iter}"
        grid[0][1] = nil
        if row_count >= 4
          merges << [1, 0, 2, 0]
          grid[1] = Array.new(col_count) if grid[1].empty?
          grid[2] = Array.new(col_count) if grid[2].empty?
          grid[1][0] = "縦結合_#{iter}"
          grid[2][0] = nil
        end
      end

      bytes = Oxcel.to_bytes(constant_memory: constant_memory) do |wb|
        wb.add_sheet("Data") do |s|
          grid.each_with_index do |row, r_idx|
            row.each_with_index do |val, c_idx|
              next if val.nil?
              next if merges.any? { |r1, c1, r2, c2| r_idx >= r1 && r_idx <= r2 && c_idx >= c1 && c_idx <= c2 }

              s.write_cell(r_idx, c_idx, val)
            end
          end

          merges.each do |r1, c1, r2, c2|
            s.merge_range(r1, c1, r2, c2, grid[r1][c1])
          end
        end
      end

      assert_valid_xlsx(bytes, "iter=#{iter} cm=#{constant_memory}")

      Tempfile.create(["diff_reader", ".xlsx"]) do |tmp|
        tmp.binmode
        tmp.write(bytes)
        tmp.flush

        [false, true].each do |expand_merged|
          [true, false].each do |coerce_integers|
            dense_bytes = Oxcel.open_bytes(bytes) do |r|
              r.read("Data", expand_merged: expand_merged, coerce_integers: coerce_integers)
            end
            dense_file = Oxcel.open(tmp.path) do |r|
              r.read("Data", expand_merged: expand_merged, coerce_integers: coerce_integers)
            end

            stream_bytes = []
            Oxcel.open_bytes(bytes) do |r|
              r.each_row("Data", expand_merged: expand_merged, coerce_integers: coerce_integers) do |row|
                stream_bytes << row
              end
            end

            stream_top = []
            Oxcel.each_row(tmp.path, sheet: "Data", expand_merged: expand_merged, coerce_integers: coerce_integers) do |row|
              stream_top << row
            end

            assert_equal normalize_grid(dense_bytes), normalize_grid(dense_file),
                         "open_bytes vs open mismatch (iter=#{iter} expand=#{expand_merged} coerce=#{coerce_integers})"
            assert_equal normalize_grid(dense_bytes), normalize_grid(stream_bytes),
                         "dense vs stream mismatch (iter=#{iter} expand=#{expand_merged} coerce=#{coerce_integers})"
            assert_equal normalize_grid(dense_bytes), normalize_grid(stream_top),
                         "dense vs Oxcel.each_row mismatch (iter=#{iter} expand=#{expand_merged} coerce=#{coerce_integers})"

            next if expand_merged || !coerce_integers

            roo_book = Oxcel::Compat::Roo::Spreadsheet.open(tmp.path)
            roo_sheet = roo_book.sheet("Data")
            roo_rows =
              if roo_sheet.last_row.nil?
                []
              else
                (roo_sheet.first_row..roo_sheet.last_row).map { |r_num| roo_sheet.row(r_num) }
              end

            assert_equal normalize_grid(dense_bytes), normalize_grid(roo_rows),
                         "dense vs Compat::Roo mismatch (iter=#{iter})"
          end
        end
      end
    end
  end

  def test_all_writer_paths_produce_valid_xlsx_and_identical_values
    records = [
      { id: 1, name: "東京支店", amount: 1200, active: true },
      { id: 2, name: "大阪支店", amount: 3400, active: false },
      { id: 3, name: "名古屋支店", amount: 5600, active: true }
    ]

    exporter_cls = Class.new do
      include Oxcel::Exporter

      sheet_name "Branches"
      column :id, header: "id"
      column :name, header: "name"
      column :amount, header: "amount"
      column :active, header: "active"
    end

    schema_cls = Class.new do
      include Oxcel::Schema

      column :id, type: :integer
      column :name, type: :string
      column :amount, type: :integer
      column :active, type: :boolean
    end

    native_std = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("Branches") do |s|
        s.add_row(%w[id name amount active])
        records.each { |r| s.add_row([r[:id], r[:name], r[:amount], r[:active]]) }
      end
    end

    native_cm = Oxcel.to_bytes(constant_memory: true) do |wb|
      wb.add_sheet("Branches") do |s|
        s.add_row(%w[id name amount active])
        records.each { |r| s.add_row([r[:id], r[:name], r[:amount], r[:active]]) }
      end
    end

    exported = exporter_cls.new(records).to_bytes

    pkg = Oxcel::Compat::Caxlsx::Package.new
    pkg.workbook.add_worksheet(name: "Branches") do |s|
      s.add_row(%w[id name amount active])
      records.each { |r| s.add_row([r[:id], r[:name], r[:amount], r[:active]]) }
    end
    caxlsx_bytes = pkg.to_stream.read

    outputs = {
      native_std: native_std,
      native_cm: native_cm,
      exporter: exported,
      caxlsx: caxlsx_bytes
    }

    expected_rows = [
      %w[id name amount active],
      [1, "東京支店", 1200, true],
      [2, "大阪支店", 3400, false],
      [3, "名古屋支店", 5600, true]
    ]

    outputs.each do |label, bytes|
      assert_valid_xlsx(bytes, label.to_s)
      actual = Oxcel.open_bytes(bytes).read("Branches", coerce_integers: true)
      assert_equal expected_rows, actual, "Readback mismatch for #{label}"

      imported = schema_cls.import(StringIO.new(bytes))
      assert imported.valid?, "Schema import failed for #{label}: #{imported.errors.inspect}"
      assert_equal records, imported.rows, "Schema rows mismatch for #{label}"
    end
  end

  def test_sparse_offset_sheets_agree_across_reader_paths
    bytes = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("Sparse") do |s|
        s.write_cell(2, 2, "C3")
        s.write_cell(2, 5, 42)
        s.merge_range(4, 2, 5, 3, "MergedBlock")
        s.write_cell(7, 4, true)
      end
    end

    assert_valid_xlsx(bytes)

    [false, true].each do |expand_merged|
      dense = Oxcel.open_bytes(bytes) { |r| r.read("Sparse", expand_merged: expand_merged, coerce_integers: true) }
      stream = []
      Oxcel.open_bytes(bytes) do |r|
        r.each_row("Sparse", expand_merged: expand_merged, coerce_integers: true) { |row| stream << row }
      end
      assert_equal normalize_grid(dense), normalize_grid(stream), "sparse offset mismatch expand=#{expand_merged}"
    end
  end

  private

  def random_cell_value(rng, row_idx, col_idx)
    case rng.rand(9)
    when 0, 1
      nil
    when 2
      "str_#{row_idx}_#{col_idx}"
    when 3
      ["日本語", "株式会社テスト", "全角ＡＢＣ", "改行\nあり", "A&B<C>"].sample(random: rng)
    when 4
      rng.rand(-10_000..10_000)
    when 5
      (rng.rand(-1000..1000) / 4.0)
    when 6
      rng.rand(2) == 0
    when 7
      Date.new(2026, rng.rand(1..12), rng.rand(1..28))
    when 8
      Oxcel.formula("=1+2")
    end
  end

  def normalize_grid(rows)
    trimmed = rows.map do |row|
      arr = row.dup
      arr.pop while !arr.empty? && arr.last.nil?
      arr
    end
    trimmed.pop while !trimmed.empty? && trimmed.last.empty?
    trimmed
  end
end
