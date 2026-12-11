# frozen_string_literal: true

require "minitest/autorun"
require "date"
require "stringio"
require "oxcel"
require "oxcel/diff"

class GcStressTest < Minitest::Test
  def test_reader_writer_template_and_diff_survive_gc_stress_and_compaction
    with_gc_stress do
      bytes = Oxcel.to_bytes(constant_memory: false) do |wb|
        style = wb.add_style(bold: true, bg_color: "#D9E1F2", num_format: "#,##0")
        wb.add_sheet("Stress") do |s|
          s.merge_range(0, 0, 0, 2, "Title", style: style)
          s.add_row(%w[Name Qty Total])
          s.add_row(["ItemA", 2, Oxcel.formula("=B3*10")], styles: [nil, style, style])
          s.add_row(["ItemB", 3, Oxcel.formula("=B4*10")])
        end
      end

      compact_gc!

      Oxcel.open_bytes(bytes) do |r|
        rows = r.read("Stress", expand_merged: true, coerce_integers: true)
        assert_equal "Title", rows[0][0]
        assert_equal "Title", rows[0][2]
        assert_equal ["ItemA", 2, 0], rows[2]

        streamed = []
        r.each_row("Stress", expand_merged: true, coerce_integers: true) do |row|
          streamed << row
          break if streamed.size == 2
        end
        assert_equal 2, streamed.size
      end

      compact_gc!

      cm_bytes = Oxcel.to_bytes(constant_memory: true) do |wb|
        wb.add_sheet("CM") do |s|
          s.add_row(["A", 1, true, Date.new(2026, 12, 12)])
          s.add_row(["B", 2, false, nil])
        end
      end
      assert_equal 2, Oxcel.open_bytes(cm_bytes).read("CM").size

      compact_gc!

      tmpl = Oxcel.to_bytes(constant_memory: false) do |wb|
        wb.add_sheet("Inv") do |s|
          s.add_row(["{{title}}", nil])
          s.add_row(["{{items.name}}", "{{items.val}}"])
          s.add_row(["Sum", Oxcel.formula("=SUM(B2:B2)")])
        end
      end

      rendered = Oxcel::Template.render_bytes(
        tmpl,
        {
          title: "GC Stress",
          items: [
            { name: "X", val: 10 },
            { name: "Y", val: 20 }
          ]
        }
      )

      compact_gc!

      Oxcel.open_bytes(rendered) do |r|
        assert_equal "GC Stress", r.read("Inv", coerce_integers: true)[0][0]
        assert_equal "SUM(B2:B3)", r.formulas("Inv")[[3, 1]]
      end

      diff = Oxcel.diff(StringIO.new(rendered), StringIO.new(rendered))
      assert diff.identical?

      compact_gc!
    end
  end

  private

  def with_gc_stress
    prev = GC.stress
    GC.stress = true
    yield
  ensure
    GC.stress = prev
  end

  def compact_gc!
    if GC.respond_to?(:verify_compaction_references)
      GC.verify_compaction_references(expand_heap: true, toward: :empty)
    else
      GC.start(full_mark: true, immediate_sweep: true)
    end
  end
end
