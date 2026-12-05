# frozen_string_literal: true

require "minitest/autorun"
require "stringio"
require "tempfile"
require "date"
require "oxcel"

class OxcelStreamingTest < Minitest::Test
  def test_true_streaming_each_row_and_lazy_early_break
    Tempfile.create(["oxcel_stream", ".xlsx"]) do |tmp|
      Oxcel.write(tmp.path, constant_memory: true) do |wb|
        wb.add_sheet("Users") do |s|
          s.add_row(%w[id name joined_on score active])
          s.stream((1..500)) { |i| [i, "User #{i}", Date.new(2026, 1, 1) + (i % 28), i * 1.5, i.even?] }
        end
      end

      # Lazy Enumerator stops immediately after 5 rows!
      first_five = Oxcel.each_row(tmp.path, coerce_integers: true).first(5)
      assert_equal 5, first_five.size
      assert_equal %w[id name joined_on score active], first_five[0]
      assert_equal [1, "User 1", Date.new(2026, 1, 2), 1.5, false], first_five[1]
      assert_equal [4, "User 4", Date.new(2026, 1, 5), 6, true], first_five[4]

      # Full stream count
      count = 0
      Oxcel.each_row(tmp.path) { |_row| count += 1 }
      assert_equal 501, count
    end
  end

  def test_streaming_from_bytes_and_stringio_with_hashes
    bytes = Oxcel.to_bytes(constant_memory: true) do |wb|
      wb.add_sheet("Items") do |s|
        s.add_row(%w[id name price])
        s.add_rows((1..30).map { |i| [i, "Item #{i}", i * 100] })
      end
    end

    rows = Oxcel.open_bytes(bytes).each_hash(coerce_integers: true, symbolize_keys: true).to_a
    assert_equal 30, rows.size
    assert_equal({ id: 1, name: "Item 1", price: 100 }, rows.first)
    assert_equal({ id: 30, name: "Item 30", price: 3000 }, rows.last)

    io_rows = Oxcel.each_hash(StringIO.new(bytes), coerce_integers: true).first(3)
    assert_equal 3, io_rows.size
    assert_equal({ "id" => 1, "name" => "Item 1", "price" => 100 }, io_rows.first)
  end

  def test_sparse_cells_and_skip_empty_rows
    bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Sparse") do |s|
        s.add_row(%w[a b c])
        s.add_row([nil, nil, nil])
        s.add_row([1, nil, 3])
      end
    end

    all_rows = Oxcel.open_bytes(bytes).each_row(coerce_integers: true, skip_empty: false).to_a
    non_empty = Oxcel.open_bytes(bytes).each_row(coerce_integers: true, skip_empty: true).to_a

    assert_equal 3, all_rows.size
    assert_equal [nil, nil, nil], all_rows[1]
    assert_equal [1, nil, 3], all_rows[2]

    assert_equal 2, non_empty.size
    assert_equal [1, nil, 3], non_empty[1]
  end

  def test_streaming_is_gc_safe_under_gc_stress
    bytes = Oxcel.to_bytes(constant_memory: true) do |wb|
      wb.add_sheet("GCStress") do |s|
        20.times do |i|
          s.add_row([i, "文字列#{i}", Date.new(2026, 12, 1) + (i % 10), i * 1.25, i.even?])
        end
      end
    end

    rows = []
    prev_stress = GC.stress
    begin
      GC.stress = true
      Oxcel.open_bytes(bytes).each_row(coerce_integers: true) { |r| rows << r }
    ensure
      GC.stress = prev_stress
    end

    assert_equal 20, rows.size
    assert_equal [0, "文字列0", Date.new(2026, 12, 1), 0, true], rows.first
    assert_equal [19, "文字列19", Date.new(2026, 12, 10), 23.75, false], rows.last
  end

  def test_reentrant_access_inside_each_row_is_safe
    bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("First") { |s| s.add_row([1, 2]) }
      wb.add_sheet("Second") { |s| s.add_row([3, 4]) }
    end

    reader = Oxcel.open_bytes(bytes)
    reader.each_row("First") do |_row|
      # Cached sheet_names works safely even while streaming
      assert_equal %w[First Second], reader.sheet_names
      # Nested read on the same Reader raises Oxcel::Error cleanly instead of Rust RefCell panic
      assert_raises(Oxcel::Error) { reader.read("Second") }
    end
  end
end
