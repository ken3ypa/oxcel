# frozen_string_literal: true

require "minitest/autorun"
require "bigdecimal"
require "date"
require "stringio"
require "tempfile"
require "tmpdir"
require "zlib"
require "oxcel"
require "oxcel/cli"
require "oxcel/compat/roo"
require "oxcel/testing"
require_relative "support/ooxml_oracle"

class AdvancedFeaturesTest < Minitest::Test
  include Oxcel::Testing::MinitestAssertions
  include OoxmlOracle::Assertions

  # Valid 1x1 red PNG image generated deterministically (67 bytes)
  TINY_PNG = [
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A,
    0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01,
    0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41,
    0x54, 0x08, 0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00,
    0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D,
    0xB0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E,
    0x44, 0xAE, 0x42, 0x60, 0x82
  ].pack("C*").freeze

  def teardown
    Oxcel.reset_config!
  end

  # --- Phase 1: Sweep-line MergeTracker, leading empty rows, concurrent GVL ---

  def test_leading_empty_rows_and_roo_streaming_coordinates
    bytes = Oxcel.to_bytes(constant_memory: false) do |workbook|
      workbook.add_sheet("Offset") do |sheet|
        sheet.write_cell(2, 0, "HeaderA")
        sheet.write_cell(2, 1, "HeaderB")
        sheet.write_cell(3, 0, "Val1")
        sheet.write_cell(3, 1, 100)
      end
    end

    # Default preserves backward-compatible behavior (starts at first populated row)
    default_rows = Oxcel.open_bytes(bytes).each_row("Offset", coerce_integers: true).to_a
    assert_equal [%w[HeaderA HeaderB], ["Val1", 100]], default_rows

    # preserve_leading_empty: true aligns 0-based index with physical Excel row numbers
    aligned = Oxcel.open_bytes(bytes).each_row("Offset", coerce_integers: true, preserve_leading_empty: true).to_a
    assert_equal 4, aligned.size
    assert_equal [], aligned[0]
    assert_equal [], aligned[1]
    assert_equal %w[HeaderA HeaderB], aligned[2]
    assert_equal ["Val1", 100], aligned[3]

    # Compat::Roo#each_row_streaming reports exact 1-indexed Excel coordinates
    roo = Oxcel::Compat::Roo::Excelx.new(StringIO.new(bytes))
    streamed = roo.sheet("Offset").each_row_streaming(offset: 2).to_a
    assert_equal [3, 1], streamed[0][0].coordinate
    assert_equal "HeaderA", streamed[0][0].value
    assert_equal [4, 2], streamed[1][1].coordinate
    assert_equal 100, streamed[1][1].value
  end

  def test_large_merged_cell_sweep_line_performance_and_correctness
    bytes = Oxcel.to_bytes(constant_memory: false) do |workbook|
      workbook.add_sheet("ManyMerges") do |sheet|
        200.times do |idx|
          base = idx * 2
          sheet.merge_range(base, 0, base + 1, 0, "Group #{idx}")
          sheet.write_cell(base, 1, idx * 10)
          sheet.write_cell(base + 1, 1, idx * 10 + 1)
        end
      end
    end

    rows = Oxcel.open_bytes(bytes).each_row("ManyMerges", coerce_integers: true, expand_merged: true).to_a
    assert_equal 400, rows.size
    assert_equal ["Group 0", 0], rows[0]
    assert_equal ["Group 0", 1], rows[1]
    assert_equal ["Group 199", 1990], rows[398]
    assert_equal ["Group 199", 1991], rows[399]
  end

  def test_parallel_threads_with_gvl_release_under_load
    threads = 4.times.map do |worker_id|
      Thread.new do
        workbook = Oxcel::Workbook.new(constant_memory: true)
        workbook.add_sheet("T#{worker_id}") do |sheet|
          sheet.add_rows(Array.new(1_500) { |row_idx| [worker_id, row_idx, "Item #{row_idx}"] })
        end
        bytes = workbook.to_bytes
        Oxcel.open_bytes(bytes) { |reader| reader.read("T#{worker_id}", coerce_integers: true).size }
      end
    end

    assert_equal [1_500, 1_500, 1_500, 1_500], threads.map(&:value)
  end

  # --- Phase 2: Images, Tables, Charts, Conditional Formats, RichText, CJK Autofit, CLI ---

  def test_images_tables_charts_conditional_formats_rich_text_and_cjk_autofit
    bytes = Oxcel.to_bytes(constant_memory: false) do |workbook|
      bold_red = workbook.add_style(bold: true, font_color: "#C00000")
      red_fill = workbook.add_style(bg_color: "#FFC7CE", font_color: "#9C0006")

      workbook.add_sheet("Dashboard") do |sheet|
        sheet.add_row(%w[商品名 売上 ステータス 備考])
        sheet.add_row(["コーヒー豆", 120_000, "OK", Oxcel.rich_text([["重要: ", bold_red], ["今月イチオシ", nil]])])
        sheet.add_row(["抹茶ラテ", -5_000, "NG", "要確認"])
        sheet.add_row(["ほうじ茶", 85_000, "OK", "定番"])

        sheet.add_table(
          0, 0, 3, 3,
          name: "SalesTable",
          headers: %w[商品名 売上 ステータス 備考],
          style: :medium9,
          banded_rows: true,
          autofilter: true
        )

        sheet.add_conditional_format(1, 1, 3, 1, type: :cell, criteria: :less_than, value: 0, style: red_fill)
        sheet.add_conditional_format(1, 2, 3, 2, type: :text, criteria: :contains, value: "NG", style: red_fill)
        sheet.add_conditional_format(1, 1, 3, 1, type: :data_bar, bar_color: "#4F81BD")
        sheet.add_conditional_format(1, 1, 3, 1, type: :two_color_scale, min_color: "#F8696B", max_color: "#63BE7B")
        sheet.add_conditional_format(1, 1, 3, 1, type: :three_color_scale, min_color: "#F8696B", mid_color: "#FFEB84", max_color: "#63BE7B")
        sheet.add_conditional_format(1, 0, 3, 0, type: :duplicate, style: red_fill)
        sheet.add_conditional_format(1, 3, 3, 3, type: :blank, style: red_fill)
        sheet.add_conditional_format(1, 1, 3, 1, type: :formula, formula: "=$B2<0", style: red_fill)

        sheet.add_chart(
          1, 5,
          type: :column,
          title: "商品別売上",
          width: 480,
          height: 300,
          series: [
            { name: "売上", categories: "=Dashboard!$A$2:$A$4", values: "=Dashboard!$B$2:$B$4" }
          ]
        )

        sheet.add_image(6, 0, TINY_PNG, scale_width: 2.0, scale_height: 2.0, alt_text: "Logo")
        sheet.add_image(7, 0, StringIO.new(TINY_PNG), fit_to_cell: true)
        sheet.autofit(cjk: true, min_width: 10, max_width: 45)
      end
    end

    assert_equal "PK\x03\x04".b, bytes.byteslice(0, 4)
    assert_xlsx_sheet(bytes, "Dashboard")
    rows = Oxcel.open_bytes(bytes).read("Dashboard", coerce_integers: true)
    assert_equal "重要: 今月イチオシ", rows[1][3]
    assert_equal(-5_000, rows[2][1])

    # CJK autofit also works cleanly with constant_memory: true
    cm_bytes = Oxcel.to_bytes(constant_memory: true) do |workbook|
      workbook.add_sheet("Japanese") do |sheet|
        sheet.add_row(["株式会社サンプル商事", "English"])
        sheet.autofit(cjk: true)
      end
    end
    assert_xlsx_rows(cm_bytes, [["株式会社サンプル商事", "English"]], sheet: "Japanese")
  end

  def test_cli_inspect_head_diff_to_csv_and_version
    Tempfile.create(["cli_left", ".xlsx"]) do |left|
      Tempfile.create(["cli_right", ".xlsx"]) do |right|
        Oxcel.write(left.path) do |workbook|
          workbook.add_sheet("Orders") do |sheet|
            sheet.add_row(%w[ID Name Amount])
            sheet.add_row([1, "Coffee", 500])
            sheet.add_row([2, "Total", Oxcel.formula("=SUM(C2:C2)")])
          end
        end
        Oxcel.write(right.path) do |workbook|
          workbook.add_sheet("Orders") do |sheet|
            sheet.add_row(%w[ID Name Amount])
            sheet.add_row([1, "Coffee", 600])
            sheet.add_row([2, "Total", Oxcel.formula("=SUM(C2:C2)")])
          end
        end

        out = StringIO.new
        err = StringIO.new
        assert_equal 0, Oxcel::CLI.run(["version"], stdout: out, stderr: err)
        assert_includes out.string, Oxcel::VERSION

        out = StringIO.new
        assert_equal 0, Oxcel::CLI.run(["inspect", left.path], stdout: out, stderr: err)
        assert_includes out.string, "Orders"
        assert_includes out.string, "formulas=1"

        out = StringIO.new
        assert_equal 0, Oxcel::CLI.run(["head", "-n", "2", left.path], stdout: out, stderr: err)
        assert_includes out.string, "Coffee"
        refute_includes out.string, "Total"

        out = StringIO.new
        assert_equal 0, Oxcel::CLI.run(["to-csv", left.path], stdout: out, stderr: err)
        assert_includes out.string, "1,Coffee,500"

        out = StringIO.new
        assert_equal 1, Oxcel::CLI.run(["diff", left.path, right.path], stdout: out, stderr: err)
        assert_includes out.string, "Orders!C2"

        out = StringIO.new
        assert_equal 0, Oxcel::CLI.run(["diff", left.path, left.path, "--formulas", "--merged"], stdout: out, stderr: err)
        assert_includes out.string, "Identical"
      end
    end
  end

  # --- Phase 3: Bidirectional Oxcel::Schema ---

  def test_bidirectional_schema_template_generation_and_import_validation
    schema_class = Class.new do
      include Oxcel::Schema

      sheet_name "Orders"
      header_row :auto
      expand_merged true

      column :order_code, header: "注文番号", aliases: ["Order Code"], required: true, pattern: /\AORD-\d+\z/, width: 18, note: "Format: ORD-0001"
      column :status, header: "ステータス", required: true, in: %w[未処理 確定 キャンセル], width: 14
      column :amount, header: "金額", type: :integer, required: true, min: 0, strip_commas: true, strip_currency: true, normalize_zenkaku: true, num_format: "#,##0", width: 14
      column :ordered_on, header: "注文日", type: :date, num_format: "yyyy/mm/dd", width: 14
      column :active, header: "有効", type: :boolean, default: true, width: 10
      column :memo, header: "備考", validate: ->(val) { "too long" if val.length > 20 }
    end

    # 1) Template generation roundtrips cleanly
    template = schema_class.template_bytes(
      sample_rows: [
        { order_code: "ORD-0001", status: "確定", amount: 12_000, ordered_on: Date.new(2026, 12, 6), active: true, memo: "Sample" }
      ]
    )
    template_result = schema_class.import(StringIO.new(template))
    assert template_result.valid?, template_result.to_s
    assert_equal 1, template_result.header_row_number
    assert_equal 1, template_result.rows.size
    assert_equal "ORD-0001", template_result.rows[0][:order_code]
    assert_equal 12_000, template_result.rows[0][:amount]
    assert_equal Date.new(2026, 12, 6), template_result.rows[0][:ordered_on]
    assert_equal true, template_result.rows[0][:active]

    # 2) Messy real-world upload: title banner on rows 1-2, parenthetical headers on row 3,
    #    full-width digits, comma-formatted currency, Japanese boolean, and invalid cells
    messy_bytes = Oxcel.to_bytes(constant_memory: false) do |workbook|
      workbook.add_sheet("Upload") do |sheet|
        sheet.add_row(["2026年12月 注文データインポート"])
        sheet.add_row(["※必須項目を入力してください"])
        sheet.add_row(["注文番号（必須）", "ステータス(必須)", "金額\n(税込)", "注文日", "有効", "備考"])
        sheet.add_row(["ORD-0010", "確定", "¥１２，５００", "2026/12/06", "はい", ""])
        sheet.add_row(["BAD-CODE", "不明", -500, "not-a-date", "maybe", "x" * 25])
      end
    end

    result = schema_class.import(StringIO.new(messy_bytes))
    assert result.invalid?
    assert_equal 3, result.header_row_number
    assert_equal 2, result.total_rows
    assert_equal 1, result.valid_count
    assert_equal(
      {
        order_code: "ORD-0010",
        status: "確定",
        amount: 12_500,
        ordered_on: Date.new(2026, 12, 6),
        active: true,
        memo: nil
      },
      result.rows[0]
    )

    error_cells = result.errors.map { |err| [err.cell_ref, err.column] }
    assert_instance_of Oxcel::Schema::Result, result
    assert_instance_of Oxcel::Schema::Issue, result.errors.first
    assert_equal 4, result.errors.first.row
    assert_equal 5, result.errors.first.row_number
    assert_includes error_cells, ["A5", :order_code]
    assert_includes error_cells, ["B5", :status]
    assert_includes error_cells, ["C5", :amount]
    assert_includes error_cells, ["D5", :ordered_on]
    assert_includes error_cells, ["E5", :active]
    assert_includes error_cells, ["F5", :memo]

    # Streaming valid-only iterator
    valid_lines = []
    error_lines = []
    schema_class.each_valid_row(
      StringIO.new(messy_bytes),
      on_error: ->(errs, line) { error_lines << [line, errs.size] }
    ) do |row, line|
      valid_lines << [line, row[:order_code]]
    end
    assert_equal [[4, "ORD-0010"]], valid_lines
    assert_equal [[5, 6]], error_lines
  end

  # --- Phase 4: Oxcel::Template (existing .xlsx fill engine) ---

  def test_xlsx_template_fill_scalars_repeating_rows_merged_shift_and_escape
    template_bytes = Oxcel.to_bytes(constant_memory: false) do |workbook|
      title_style = workbook.add_style(bold: true, font_size: 14, bg_color: "#1F4E78", font_color: "#FFFFFF")
      money_style = workbook.add_style(num_format: "#,##0", align: :right)

      workbook.add_sheet("Invoice") do |sheet|
        sheet.merge_range(0, 0, 0, 2, "請求書: {{customer.name}} 御中", style: title_style)
        sheet.add_row(["発行日", "{{issued_on}}", nil])
        sheet.add_row(%w[品目 数量 金額])
        sheet.add_row(["{{items.name}}", "{{items.qty}}", "{{items.amount}}"], styles: [nil, nil, money_style])
        sheet.merge_range(4, 0, 4, 1, "合計")
        sheet.write_cell(4, 2, "{{total}}", style: money_style)
      end
    end

    filled_bytes = Oxcel::Template.render_bytes(
      template_bytes,
      {
        customer: { name: "株式会社サンプル" },
        issued_on: Date.new(2026, 12, 6),
        items: [
          { name: "サーバー保守", qty: 1, amount: 50_000 },
          { name: "SSL更新", qty: 2, amount: 12_000 },
          { name: "=DANGEROUS()", qty: 1, amount: 0 }
        ],
        total: 62_000
      },
      escape_formulas: true
    )

    Oxcel.open_bytes(filled_bytes) do |reader|
      rows = reader.read("Invoice", coerce_integers: true)
      assert_equal "請求書: 株式会社サンプル 御中", rows[0][0]
      assert_equal ["発行日", "2026-12-06", nil], rows[1]
      assert_equal %w[品目 数量 金額], rows[2]
      assert_equal ["サーバー保守", 1, 50_000], rows[3]
      assert_equal ["SSL更新", 2, 12_000], rows[4]
      assert_equal ["'=DANGEROUS()", 1, 0], rows[5]
      assert_equal ["合計", nil, 62_000], rows[6]

      # Footer merged cell shifted from row 4 (A5:B5) to row 6 (A7:B7)
      assert_equal [[0, 0, 0, 2], [6, 0, 6, 1]], reader.merged_regions("Invoice")
    end
  end

  # --- Phase 5: Structural diff, AR fast_pluck, and Testing helpers ---

  def test_structural_diff_checks_formulas_and_merged_regions
    left = Oxcel.to_bytes(constant_memory: false) do |workbook|
      workbook.add_sheet("Report") do |sheet|
        sheet.merge_range(0, 0, 0, 1, "Title")
        sheet.add_row([10, Oxcel.formula("=A2*2")])
      end
    end
    right = Oxcel.to_bytes(constant_memory: false) do |workbook|
      workbook.add_sheet("Report") do |sheet|
        sheet.add_row(["Title", nil])
        sheet.add_row([10, Oxcel.formula("=A2*3")])
      end
    end

    # Value-only diff sees them as identical (uncached formulas read as nil)
    val_diff = Oxcel.diff(StringIO.new(left), StringIO.new(right))
    assert val_diff.identical?

    # Structural diff catches both formula and merged-region divergence
    struct_diff = Oxcel.diff(StringIO.new(left), StringIO.new(right), check_formulas: true, check_merged: true)
    assert struct_diff.different?
    assert_equal 1, struct_diff.formula_differences.size
    assert_includes struct_diff.merged_differences.keys, "Report"
    assert_includes struct_diff.to_s, "[formula]"
    assert_includes struct_diff.to_s, "[merged]"
  end

  def test_resource_fast_pluck_skips_model_instantiation
    fake_relation_class = Class.new do
      attr_reader :each_called, :pluck_calls

      def initialize(rows)
        @rows = rows
        @each_called = false
        @pluck_calls = []
      end

      def each
        @each_called = true
        raise "Model instantiation path should not be called when fast_pluck is active"
      end

      def in_batches(of: 1000)
        @rows.each_slice(of) do |slice|
          batch = Struct.new(:slice, :calls) do
            def pluck(*cols)
              calls << cols
              slice.map { |row| cols.size == 1 ? row[cols[0]] : cols.map { |c| row[c] } }
            end
          end.new(slice, @pluck_calls)
          yield batch
        end
      end

      def pluck(*cols)
        @pluck_calls << cols
        @rows.map { |row| cols.map { |c| row[c] } }
      end
    end

    exporter_class = Class.new do
      include Oxcel::Exporter

      sheet_name "FastOrders"
      fast_pluck true
      columns :id, :name, :amount
    end

    relation = fake_relation_class.new([
      { id: 1, name: "Alpha", amount: 100 },
      { id: 2, name: "Beta", amount: 250 }
    ])

    bytes = exporter_class.new(relation).to_bytes
    refute relation.each_called
    assert_equal [[:id, :name, :amount]], relation.pluck_calls
    assert_xlsx_rows(
      bytes,
      [%w[id name amount], [1, "Alpha", 100], [2, "Beta", 250]],
      sheet: "FastOrders"
    )
    assert_xlsx_equal(bytes, bytes, check_formulas: true, check_merged: true)

    matcher = Object.new.extend(Oxcel::Testing::RSpecMatchers).have_sheet("FastOrders").with_rows(
      [%w[id name amount], [1, "Alpha", 100], [2, "Beta", 250]]
    )
    assert matcher.matches?(bytes), matcher.failure_message
  end

  def test_template_edge_cases_missing_keys_zero_items_non_finite_and_row_formulas
    template_bytes = Oxcel.to_bytes(constant_memory: false) do |workbook|
      workbook.add_sheet("Calc") do |sheet|
        sheet.add_row(%w[Name Qty Price Subtotal Note])
        sheet.add_row(["{{items.name}}", "{{items.qty}}", "{{items.price}}", Oxcel.formula("=B2*C2+$A$1+C$2"), "{{items.note}}"])
        sheet.add_row(["Timestamp", "{{ts}}", "{{nan_val}}", "{{inf_val}}", nil])
      end
    end

    filled = Oxcel::Template.render_bytes(
      template_bytes,
      {
        ts: DateTime.new(2026, 12, 6, 14, 30, 45),
        nan_val: Float::NAN,
        inf_val: Float::INFINITY,
        items: [
          { name: "Widget", qty: 2, price: 100 },
          { name: "Gadget", qty: 3, price: 200, note: "Express" }
        ]
      }
    )

    assert_valid_xlsx(filled)
    Oxcel.open_bytes(filled) do |reader|
      rows = reader.read("Calc", coerce_integers: true)
      assert_equal ["Widget", 2, 100, nil, nil], rows[1]
      assert_equal ["Gadget", 3, 200, nil, "Express"], rows[2]
      assert_equal ["Timestamp", "2026-12-06 14:30:45", nil, nil, nil], rows[3]

      formulas = reader.formulas("Calc")
      assert_equal "B2*C2+$A$1+C$2", formulas[[1, 3]]
      assert_equal "B3*C3+$A$1+C$2", formulas[[2, 3]]
    end

    zero_template = Oxcel.to_bytes(constant_memory: false) do |workbook|
      workbook.add_sheet("Zero") do |sheet|
        sheet.merge_range(0, 0, 2, 0, "Sidebar")
        sheet.write_cell(0, 1, "Header")
        sheet.write_cell(1, 1, "{{items.name}}")
        sheet.merge_range(2, 1, 2, 2, "Footer")
      end
    end

    zero_filled = Oxcel::Template.render_bytes(zero_template, { items: [] })
    assert_valid_xlsx(zero_filled)
    Oxcel.open_bytes(zero_filled) do |reader|
      rows = reader.read("Zero", coerce_integers: true)
      assert_equal 2, rows.size
      assert_equal [[0, 0, 1, 0], [1, 1, 1, 2]], reader.merged_regions("Zero")
    end
  end

  def test_cross_workbook_style_guard_for_inline_cell_write_cell_and_rich_text
    other_workbook = Oxcel::Workbook.new(constant_memory: false)
    foreign_style = other_workbook.add_style(bold: true)

    assert_raises(ArgumentError) do
      Oxcel.to_bytes(constant_memory: false) do |workbook|
        workbook.add_sheet("S1") do |sheet|
          sheet.add_row([Oxcel.cell("bad", style: foreign_style)])
        end
      end
    end

    assert_raises(ArgumentError) do
      Oxcel.to_bytes(constant_memory: false) do |workbook|
        workbook.add_sheet("S1") do |sheet|
          sheet.write_cell(0, 0, Oxcel.cell("bad", style: foreign_style))
        end
      end
    end

    assert_raises(ArgumentError) do
      Oxcel.to_bytes(constant_memory: false) do |workbook|
        workbook.add_sheet("S1") do |sheet|
          sheet.add_row([Oxcel.rich_text([["bad", foreign_style]])])
        end
      end
    end

    bytes = Oxcel.to_bytes(constant_memory: false, escape_formulas: true) do |workbook|
      own_style = workbook.add_style(bold: true)
      workbook.add_sheet("OK") do |sheet|
        sheet.write_cell(0, 0, Oxcel.cell("styled", style: own_style))
        sheet.add_row([Oxcel.rich_text([["", nil], ["=1+1", own_style]])])
        sheet.add_row([Oxcel.rich_text([["", own_style]])])
      end
    end

    rows = Oxcel.open_bytes(bytes).read("OK")
    assert_equal "styled", rows[0][0]
    assert_equal "'=1+1", rows[1][0]
    assert_nil rows[2] || rows[2]&.first
  end

  def test_string_cell_conditional_format_and_numeric_cjk_autofit
    bytes = Oxcel.to_bytes(constant_memory: false) do |workbook|
      ok_style = workbook.add_style(bg_color: "#C6EFCE", font_color: "#006100")
      workbook.add_sheet("Metrics") do |sheet|
        sheet.merge_range(0, 0, 1, 0, "ステータス")
        sheet.write_cell(0, 1, 123_456_789.25)
        sheet.write_cell(0, 2, Time.new(2026, 12, 6, 10, 20, 30))
        sheet.write_cell(0, 3, true)
        sheet.write_cell(0, 4, Oxcel.link("https://example.com", "リンク先テキスト"))
        sheet.write_cell(2, 0, "OK")
        sheet.add_conditional_format(2, 0, 2, 0, type: :cell, criteria: :equal_to, value: "OK", style: ok_style)
        sheet.autofit(cjk: true, min_width: 8, max_width: 40)
      end
    end

    assert_xlsx_sheet(bytes, "Metrics")
    rows = Oxcel.open_bytes(bytes).read("Metrics", coerce_integers: true)
    assert_equal "OK", rows[2][0]
  end

  def test_schema_missing_headers_japanese_dates_unicode_minus_and_offset_columns
    schema_class = Class.new do
      include Oxcel::Schema

      column :amount, header: "金額", type: :integer, required: true, normalize_zenkaku: true, strip_commas: true
      column :issued_on, header: "発行日", type: :date, required: true
      column :logged_at, header: "記録日時", type: :datetime
    end

    wrong_headers = Oxcel.to_bytes(constant_memory: false) do |workbook|
      workbook.add_sheet("Sheet1") do |sheet|
        sheet.add_row(%w[Foo Bar])
        sheet.add_row([1, 2])
      end
    end
    missing_result = schema_class.import(StringIO.new(wrong_headers))
    assert missing_result.invalid?
    assert_equal 0, missing_result.total_rows
    assert_equal 2, missing_result.errors.size

    offset_bytes = Oxcel.to_bytes(constant_memory: false) do |workbook|
      workbook.add_sheet("Sheet1") do |sheet|
        sheet.write_cell(1, 1, "金額")
        sheet.write_cell(1, 2, "発行日")
        sheet.write_cell(1, 3, "記録日時")
        sheet.write_cell(2, 1, "−１，２５０")
        sheet.write_cell(2, 2, "2026年12月6日")
        sheet.write_cell(2, 3, "2026年12月6日 14:30:00")
        sheet.write_cell(3, 1, "bad")
        sheet.write_cell(3, 2, "2026年12月6日")
      end
    end

    offset_result = schema_class.import(StringIO.new(offset_bytes))
    assert offset_result.invalid?
    assert_equal 2, offset_result.header_row_number
    assert_equal 2, offset_result.total_rows
    assert_equal 1, offset_result.valid_count
    assert_equal(-1_250, offset_result.rows[0][:amount])
    assert_equal Date.new(2026, 12, 6), offset_result.rows[0][:issued_on]
    assert_equal Time.utc(2026, 12, 6, 14, 30, 0), offset_result.rows[0][:logged_at]
    assert_equal "B4", offset_result.errors[0].cell_ref
    assert_equal 3, offset_result.errors[0].row
    assert_equal 4, offset_result.errors[0].row_number
  end

  def test_diff_detects_leading_row_and_column_shifts
    left = Oxcel.to_bytes(constant_memory: false) do |workbook|
      workbook.add_sheet("S1") { |sheet| sheet.write_cell(0, 0, "hello") }
    end
    right = Oxcel.to_bytes(constant_memory: false) do |workbook|
      workbook.add_sheet("S1") { |sheet| sheet.write_cell(4, 2, "hello") }
    end

    result = Oxcel.diff(StringIO.new(left), StringIO.new(right))
    assert result.different?
    assert_equal %w[A1 C5], result.differences.map(&:cell_ref)
  end

  def test_cli_cjk_alignment_and_negative_rows_guard
    Tempfile.create(["cli_cjk", ".xlsx"]) do |file|
      Oxcel.write(file.path) do |workbook|
        workbook.add_sheet("Sheet1") do |sheet|
          sheet.add_row(%w[商品名 価格])
          sheet.add_row(["茶", 100])
        end
      end

      out = StringIO.new
      err = StringIO.new
      assert_equal 2, Oxcel::CLI.run(["head", "-n", "-1", file.path], stdout: out, stderr: err)
      assert_includes err.string, "must be >= 0"

      out = StringIO.new
      err = StringIO.new
      assert_equal 0, Oxcel::CLI.run(["head", file.path], stdout: out, stderr: err)
      lines = out.string.lines.map(&:chomp)
      assert_equal "商品名 | 価格", lines[0]
      assert_equal "-------+-----", lines[1]
      assert_equal "茶     | 100 ", lines[2]
    end
  end

  def test_testing_helpers_xls_binary_bytes_and_extensionless_tempfiles
    xls_bytes = File.binread(File.expand_path("fixtures/sample.xls", __dir__))
    assert_xlsx_sheet(xls_bytes, "Legacy")

    %w[sample.ods sample.xlsb].each do |fixture_name|
      fixture_bytes = File.binread(File.expand_path("fixtures/#{fixture_name}", __dir__))
      Tempfile.create("no_ext_fixture") do |tmp|
        tmp.binmode
        tmp.write(fixture_bytes)
        tmp.flush
        Oxcel.open(tmp.path) do |reader|
          refute_empty reader.sheet_names
          refute_empty reader.read
        end
      end
    end
  end

  def test_autofit_cjk_width_bounds_do_not_panic_and_validate_inputs
    assert_raises(ArgumentError) do
      Oxcel.to_bytes(constant_memory: false) do |wb|
        wb.add_sheet("S") do |s|
          s.add_row(["Hello"])
          s.autofit(cjk: true, min_width: 40, max_width: 20)
        end
      end
    end

    assert_raises(ArgumentError) do
      Oxcel.to_bytes(constant_memory: false) do |wb|
        wb.add_sheet("S") do |s|
          s.add_row(["Hello"])
          s.autofit(cjk: true, min_width: Float::NAN)
        end
      end
    end

    bytes = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("S1") do |s|
        s.add_row(["Hello"])
        s.autofit(cjk: true, max_width: 5)
      end
      wb.add_sheet("S2") do |s|
        s.add_row(["Hello"])
        s.autofit(cjk: true, min_width: 80)
      end
    end
    assert_xlsx_sheet(bytes, "S1")
    assert_xlsx_sheet(bytes, "S2")
  end

  def test_read_and_each_row_expand_merged_parity_beyond_used_bounds
    bytes = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("BannerOnly") do |s|
        s.merge_range(0, 0, 2, 2, "Banner")
      end
    end

    expected = Array.new(3) { %w[Banner Banner Banner] }
    Oxcel.open_bytes(bytes) do |reader|
      assert_equal expected, reader.read("BannerOnly", expand_merged: true)
      assert_equal expected, reader.each_row("BannerOnly", expand_merged: true).to_a
    end
  end

  def test_caxlsx_merge_cells_preserves_anchor_value_and_autowidth
    require "oxcel/compat/caxlsx"
    pkg = Oxcel::Compat::Caxlsx::Package.new(constant_memory: false)
    pkg.use_autowidth = true
    pkg.workbook.add_worksheet(name: "Report") do |sheet|
      title_style = pkg.workbook.styles.add_style(
        b: true,
        alignment: { horizontal: :left, vertical: :center }
      )
      sheet.add_row(["Total Title", nil, nil], style: title_style)
      sheet.merge_cells("A1:C1")
      sheet.add_data_validation("A2:A5", type: "list", formula1: '"A,B"')
    end

    bytes = pkg.to_stream.read
    Oxcel.open_bytes(bytes) do |reader|
      assert_equal [["Total Title"]], reader.read("Report")
      assert_equal [["Total Title", "Total Title", "Total Title"]], reader.read("Report", expand_merged: true)
      assert_equal [[0, 0, 0, 2]], reader.merged_regions("Report")
    end
  end

  def test_roo_compat_offset_sheet_coordinates_match_streaming
    bytes = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("Offset") do |s|
        s.write_cell(2, 1, "Header")
        s.write_cell(3, 1, 999)
      end
    end

    roo = Oxcel::Compat::Roo::Excelx.new(StringIO.new(bytes))
    sheet = roo.sheet("Offset")
    assert_equal 3, sheet.first_row
    assert_equal 4, sheet.last_row
    assert_equal 2, sheet.first_column
    assert_equal 2, sheet.last_column
    assert_equal "Header", sheet.cell(3, "B")
    assert_equal 999, sheet.cell(4, "B")
    assert_equal [nil, 999], sheet.row(4)
  end

  def test_schema_fullwidth_yen_nan_rejection_and_long_dropdown_spill
    schema = Class.new do
      include Oxcel::Schema

      sheet_name "Items"
      column :price, header: "価格", type: :float, min: 0, strip_commas: true, strip_currency: true, normalize_zenkaku: true
      column :category, header: "カテゴリ", in: (1..40).map { |i| "Category_Item_#{i}" }
    end

    template = schema.template_bytes
    Oxcel.open_bytes(template) do |reader|
      assert_equal %w[Items _oxcel_lists], reader.sheet_names
      meta = reader.sheets_metadata
      assert_equal :visible, meta[0][:visibility]
      assert_equal :hidden, meta[1][:visibility]
    end

    upload = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("Items") do |sh|
        sh.add_row(%w[価格 カテゴリ])
        sh.add_row(["￥１２，５００", "Category_Item_1"])
        sh.add_row(["＄９９．５", "Category_Item_2"])
        sh.add_row(["NaN", "Category_Item_1"])
        sh.add_row(["Infinity", "Category_Item_1"])
      end
    end

    result = schema.import(StringIO.new(upload))
    assert result.invalid?
    assert_equal 2, result.valid_count
    assert_equal 12_500.0, result.rows[0][:price]
    assert_equal 99.5, result.rows[1][:price]
    assert_equal 2, result.error_count
    assert_equal %w[A4 A5], result.errors.map(&:cell_ref)
  end

  def test_template_prevents_second_order_injection_strips_ctrl_and_ignores_rph_furigana
    tmpl = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("S") do |sh|
        sh.add_row(["{{a}} / {{b}}", "{{ctrl}}", "{{customer}}"])
      end
    end

    filled = Oxcel::Template.render_bytes(
      tmpl,
      { a: "{{b}}", b: "SECRET", ctrl: "hello\x00\x0Bworld", customer: "山田" }
    )
    rows = Oxcel.open_bytes(filled).read("S")
    assert_equal ["{{b}} / SECRET", "hello\x00\x0Bworld", "山田"], rows[0]
    sheet_xml = read_zip_entry(filled, "xl/worksheets/sheet1.xml")
    refute_includes sheet_xml, "\x00"
    refute_includes sheet_xml, "\x0B"
    assert_includes sheet_xml, "hello_x0000__x000B_world"

    require "zlib"
    raw_sheet_xml = <<~XML
      <?xml version="1.0" encoding="UTF-8"?>
      <worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
        <dimension ref="A1:A1"/>
        <sheetData>
          <row r="1">
            <c r="A1" t="inlineStr"><is><t>{{customer}}&#10;御中</t><rPh sb="0" eb="2"><t>オンチュウ</t></rPh></is></c>
          </row>
        </sheetData>
      </worksheet>
    XML
    patched = replace_zip_entry(tmpl, "xl/worksheets/sheet1.xml", raw_sheet_xml)
    rendered = Oxcel::Template.render_bytes(patched, { customer: "株式会社テスト" })
    assert_equal [["株式会社テスト\n御中"]], Oxcel.open_bytes(rendered).read("S")
  end

  def test_reader_unlinked_tempfile_pathname_and_closed_workbook_add_style
    require "pathname"

    bytes = Oxcel.to_bytes(constant_memory: false) do |wb|
      s1 = wb.add_style(bold: true, italic: nil)
      s2 = wb.add_style(bold: true)
      assert_equal s1.id, s2.id
      wb.add_sheet("S") { |s| s.add_row(["OK"], style: s1) }
    end

    wb = Oxcel::Workbook.new(constant_memory: false)
    wb.add_sheet("S") { |s| s.add_row([1]) }
    wb.to_bytes
    assert_raises(Oxcel::ClosedWorkbookError) { wb.add_style(bold: true) }

    tf = Tempfile.new("oxcel_unlinked_test")
    begin
      tf.binmode
      tf.write(bytes)
      tf.rewind
      tf.unlink
      assert_equal [["OK"]], Oxcel.open(tf) { |r| r.read("S") }
    ensure
      tf.close
    end

    Tempfile.create(["oxcel_pathname", ".xlsx"]) do |file|
      file.binmode
      file.write(bytes)
      file.flush
      pn = Pathname.new(file.path)
      out = Oxcel::Template.render_bytes(pn, {})
      assert_equal [["OK"]], Oxcel.open_bytes(out).read("S")
    end
  end

  def test_encrypted_agile_xlsx_decryption_across_reader_schema_roo_and_cli
    fixture = File.expand_path("fixtures/encrypted_agile.xlsx", __dir__)
    encrypted_bytes = File.binread(fixture)

    err_missing = assert_raises(Oxcel::FileError) { Oxcel.read(fixture) }
    assert_includes err_missing.message, "password-protected"

    err_wrong = assert_raises(Oxcel::FileError) { Oxcel.read(fixture, password: "wrong-password") }
    assert_includes err_wrong.message, "Invalid password"

    expected = [
      %w[ID Customer Amount],
      [1, "株式会社サンプル", 125_000],
      [2, "テスト商事", 88_500]
    ]
    assert_equal expected, Oxcel.read(fixture, password: "oxcel-test-pass", coerce_integers: true)
    assert_equal expected, Oxcel.open_bytes(encrypted_bytes, password: "oxcel-test-pass") { |r| r.read(coerce_integers: true) }
    assert_equal ["Secret"], Oxcel.sheet_names(fixture, password: "oxcel-test-pass")
    assert_equal expected, Oxcel.each_row(fixture, password: "oxcel-test-pass", coerce_integers: true).to_a

    hashes = Oxcel.each_hash(fixture, password: "oxcel-test-pass", coerce_integers: true, symbolize_keys: true).to_a
    assert_equal({ ID: 1, Customer: "株式会社サンプル", Amount: 125_000 }, hashes[0])

    schema = Class.new do
      include Oxcel::Schema

      column :id, header: "ID", type: :integer, required: true
      column :customer, header: "Customer", required: true
      column :amount, header: "Amount", type: :integer, required: true
    end
    import_res = schema.import(fixture, password: "oxcel-test-pass")
    assert import_res.valid?, import_res.to_s
    assert_equal 2, import_res.valid_count
    assert_equal "株式会社サンプル", import_res.rows[0][:customer]

    roo = Oxcel::Compat::Roo::Excelx.new(fixture, password: "oxcel-test-pass")
    assert_equal 125_000, roo.cell(2, "C")
    roo.close

    ENV["OXCEL_TEST_PW"] = "oxcel-test-pass"
    begin
      out = StringIO.new
      err = StringIO.new
      assert_equal 0, Oxcel::CLI.run(["head", "--password-env", "OXCEL_TEST_PW", fixture], stdout: out, stderr: err)
      assert_includes out.string, "株式会社サンプル"
    ensure
      ENV.delete("OXCEL_TEST_PW")
    end

    plain_xls = File.expand_path("fixtures/sample.xls", __dir__)
    assert_equal ["Legacy"], Oxcel.sheet_names(plain_xls, password: "unused")
  end

  def test_template_shifts_autofilter_conditional_formatting_data_validations_and_print_area
    base = Oxcel.to_bytes(constant_memory: false) do |wb|
      alert = wb.add_style(bg_color: "#FFC7CE")
      wb.add_sheet("Sales, 2026") do |sheet|
        sheet.add_row(["Invoice", nil, nil])
        sheet.add_row(["Date", "{{date}}", nil])
        sheet.add_row(%w[Item Status Amount])
        sheet.add_row(["{{items.name}}", "{{items.status}}", "{{items.amount}}"])
        sheet.add_row(["Total", nil, "{{total}}"])
        sheet.autofilter(2, 0, 3, 2)
        sheet.add_conditional_format(3, 2, 3, 2, type: :cell, criteria: :greater_than, value: 1000, style: alert)
        sheet.add_dropdown(3, 1, 499, 1, %w[Open Paid])
      end
    end

    wb_xml = read_zip_entry(base, "xl/workbook.xml")
    patched_wb_xml = wb_xml.sub(
      "<calcPr",
      "<definedNames><definedName name=\"_xlnm.Print_Area\" localSheetId=\"0\">'Sales, 2026'!$A$1:$C$30</definedName></definedNames><calcPr"
    )
    tmpl = replace_zip_entry(base, "xl/workbook.xml", patched_wb_xml)

    filled = Oxcel::Template.render_bytes(
      tmpl,
      {
        date: "2026-12-06",
        items: [
          { name: "Plan A", status: "Paid", amount: 5_000 },
          { name: "Plan B", status: "Open", amount: 2_000 },
          { name: "Plan C", status: "Paid", amount: 500 }
        ],
        total: 7_500
      }
    )

    assert_valid_xlsx(filled)
    sheet_xml = read_zip_entry(filled, "xl/worksheets/sheet1.xml")
    out_wb_xml = read_zip_entry(filled, "xl/workbook.xml")

    assert_includes sheet_xml, 'autoFilter ref="A3:C6"'
    assert_includes sheet_xml, 'conditionalFormatting sqref="C4:C6"'
    assert_includes sheet_xml, 'sqref="B4:B502"'
    assert_includes out_wb_xml, "'Sales, 2026'!$A$1:$C$32"

    rows = Oxcel.open_bytes(filled).read("Sales, 2026", coerce_integers: true)
    assert_equal 7, rows.size
    assert_equal ["Total", nil, 7_500], rows[6]

    degenerate_merge_tmpl = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("M") do |sheet|
        sheet.write_cell(0, 0, "Keep")
        sheet.merge_range(1, 0, 2, 0, "TwoRow")
        sheet.write_cell(1, 1, "{{items.name}}")
        sheet.write_cell(2, 1, "Footer")
      end
    end
    zero_merged = Oxcel::Template.render_bytes(degenerate_merge_tmpl, { items: [] })
    assert_valid_xlsx(zero_merged)
    Oxcel.open_bytes(zero_merged) do |reader|
      assert_equal [], reader.merged_regions("M")
    end
  end

  def test_schema_distinguishes_parenthetical_header_pairs_and_align_general
    schema = Class.new do
      include Oxcel::Schema

      column :name, header: "氏名", required: true
      column :name_kana, header: "氏名（カナ）", required: true
      column :amount_ex, header: "金額（税抜）", type: :integer, required: true
      column :amount_inc, header: "金額（税込）", type: :integer, required: true
    end

    bytes = Oxcel.to_bytes(constant_memory: false) do |wb|
      general_style = wb.add_style(align: :general)
      wb.add_sheet("Data") do |sheet|
        sheet.add_row(["氏名", "氏名（カナ）", "金額（税抜）", "金額（税込）"], style: general_style)
        sheet.add_row(["山田太郎", "ヤマダタロウ", 10_000, 11_000])
      end
    end

    result = schema.import(StringIO.new(bytes))
    assert result.valid?, result.to_s
    assert_equal(
      { name: "山田太郎", name_kana: "ヤマダタロウ", amount_ex: 10_000, amount_inc: 11_000 },
      result.rows[0]
    )
  end

  def test_four_round_audit_regressions
    fixture = File.expand_path("fixtures/encrypted_agile.xlsx", __dir__)
    roo_open = Oxcel::Compat::Roo::Spreadsheet.open(fixture, password: "oxcel-test-pass")
    assert_equal 125_000, roo_open.cell(2, "C")
    roo_open.close

    offset_bytes = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("Off") do |sheet|
        sheet.write_cell(2, 1, "H1")
        sheet.write_cell(2, 2, "H2")
        sheet.write_cell(3, 1, "V1")
      end
    end
    roo_pad = Oxcel::Compat::Roo::Excelx.new(StringIO.new(offset_bytes))
    padded = roo_pad.sheet("Off").each_row_streaming(offset: 2, pad_cells: true).to_a
    assert_equal [3, 3], padded.map(&:size)
    roo_pad.close

    schema = Class.new do
      include Oxcel::Schema

      column :flag, header: "Flag", type: :boolean, default: false
      column :amt, header: "Amt", type: :decimal, min: BigDecimal("0.01")
      column :raw, header: "Raw", type: :string, strip: false
    end
    ws_bytes = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("S") do |sheet|
        sheet.add_row(%w[Flag Amt Raw])
        sheet.add_row(["", nil, "   "])
        sheet.add_row(["true", "0.00", "ok"])
      end
    end
    res = schema.import(StringIO.new(ws_bytes))
    assert_equal 2, res.total_rows
    assert_equal({ flag: false, amt: nil, raw: "   " }, res.rows[0])
    assert_includes res.errors[0].message, "0.01"

    cf_bytes = Oxcel.to_bytes(constant_memory: false) do |wb|
      st = wb.add_style(bold: true)
      wb.add_sheet("CF") do |sheet|
        sheet.add_row(["OK"])
        sheet.add_conditional_format(0, 0, 0, 0, type: :cell, criteria: :equal_to, value: :OK, style: st)
      end
    end
    assert_xlsx_sheet(cf_bytes, "CF")

    d1 = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("A") { |s| s.add_row([1]) }
      wb.add_sheet("B") { |s| s.add_row([2]) }
    end
    d2 = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("A") { |s| s.add_row([1]) }
      wb.add_sheet("C") { |s| s.add_row([3]) }
    end
    diff = Oxcel.diff(StringIO.new(d1), StringIO.new(d2), sheets: ["A"])
    assert diff.identical?
    assert_equal "Identical (1 sheet(s))", diff.summary

    Tempfile.create(["cli_oob", ".xlsx"]) do |tmp|
      File.binwrite(tmp.path, cf_bytes)
      out = StringIO.new
      err = StringIO.new
      assert_equal 2, Oxcel::CLI.run(["head", "-s", "99", tmp.path], stdout: out, stderr: err)
      assert_includes err.string, "Error:"
    end

    shared_base = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("Sh") do |sheet|
        sheet.add_row(%w[Name Qty Price Total])
        sheet.add_row(["{{items.name}}", "{{items.qty}}", "{{items.price}}", Oxcel.formula("=B2*C2")])
      end
    end
    sh_xml = read_zip_entry(shared_base, "xl/worksheets/sheet1.xml")
    patched_sh_xml = sh_xml.sub("<f>B2*C2</f>", '<f t="shared" ref="D2:D2" si="0">B2*C2</f><v/>')
    shared_tmpl = replace_zip_entry(shared_base, "xl/worksheets/sheet1.xml", patched_sh_xml)
    shared_out = Oxcel::Template.render_bytes(
      shared_tmpl,
      { items: [{ name: "A", qty: 2, price: 10 }, { name: "B", qty: 3, price: 20 }] }
    )
    out_sh_xml = read_zip_entry(shared_out, "xl/worksheets/sheet1.xml")
    assert_includes out_sh_xml, "<f>B3*C3</f>"
    refute_includes out_sh_xml, "<v/>"
  end

  def test_round1_giant_merged_region_rejected_without_oom
    base = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("S") { |s| s.add_row(["Anchor"]) }
    end
    xml = read_zip_entry(base, "xl/worksheets/sheet1.xml")
    evil_xml = xml.sub(
      "</sheetData>",
      '</sheetData><mergeCells count="1"><mergeCell ref="A1:XFD1048576"/></mergeCells>'
    )
    evil = replace_zip_entry(base, "xl/worksheets/sheet1.xml", evil_xml)

    err_read = assert_raises(Oxcel::Error) { Oxcel.read(StringIO.new(evil), expand_merged: true) }
    assert_includes err_read.message, "safety"

    err_stream = assert_raises(Oxcel::Error) do
      Oxcel.each_row(StringIO.new(evil), expand_merged: true).to_a
    end
    assert_includes err_stream.message, "safety"
  end

  def test_round2_template_handles_namespace_prefix_and_uppercase_zip_paths
    zip_bytes = build_zip_bytes(
      "[Content_Types].xml" =>
        '<?xml version="1.0" encoding="UTF-8"?>' \
        '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">' \
        '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>' \
        '<Default Extension="xml" ContentType="application/xml"/>' \
        '<Override PartName="/XL/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>' \
        '<Override PartName="/XL/worksheets/Sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>' \
        "</Types>",
      "_rels/.rels" =>
        '<?xml version="1.0" encoding="UTF-8"?>' \
        '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' \
        '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="XL/workbook.xml"/>' \
        "</Relationships>",
      "XL/workbook.xml" =>
        '<?xml version="1.0" encoding="UTF-8"?>' \
        '<x:workbook xmlns:x="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">' \
        '<x:sheets><x:sheet name="Sheet1" sheetId="1" r:id="rId1"/></x:sheets>' \
        '<x:definedNames><x:definedName name="_xlnm.Print_Area" localSheetId="0">Sheet1!$A$1:$B$2</x:definedName></x:definedNames>' \
        "</x:workbook>",
      "XL/_rels/workbook.xml.rels" =>
        '<?xml version="1.0" encoding="UTF-8"?>' \
        '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' \
        '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="../XL/worksheets/Sheet1.xml"/>' \
        "</Relationships>",
      "XL/worksheets/Sheet1.xml" =>
        '<?xml version="1.0" encoding="UTF-8"?>' \
        '<x:worksheet xmlns:x="http://schemas.openxmlformats.org/spreadsheetml/2006/main">' \
        '<x:dimension ref="A1:B2"/>' \
        "<x:sheetData>" \
        '<x:row r="1"><x:c r="A1" t="inlineStr"><x:is><x:t>{{title}}</x:t></x:is></x:c></x:row>' \
        '<x:row r="2"><x:c r="A2" t="inlineStr"><x:is><x:t>{{items.name}}</x:t></x:is></x:c><x:c r="B2" t="inlineStr"><x:is><x:t>{{items.qty}}</x:t></x:is></x:c></x:row>' \
        "</x:sheetData>" \
        "</x:worksheet>"
    )

    rendered = Oxcel::Template.render_bytes(
      StringIO.new(zip_bytes),
      { title: "Prefixed Report", items: [{ name: "Apple", qty: 3 }, { name: "Pear", qty: 5 }] }
    )
    sheet_xml = read_zip_entry(rendered, "XL/worksheets/Sheet1.xml")
    wb_xml = read_zip_entry(rendered, "XL/workbook.xml")
    assert_includes sheet_xml, "Prefixed Report"
    assert_includes sheet_xml, "Apple"
    assert_includes sheet_xml, "Pear"
    assert_includes sheet_xml, '<x:dimension ref="A1:B3"/>'
    assert_includes wb_xml, "Sheet1!$A$1:$B$3"
  end

  def test_round4_formula_injection_hardening_across_newline_link_table_and_template
    bytes = Oxcel.to_bytes(constant_memory: false, escape_formulas: true) do |wb|
      wb.add_sheet("Sec") do |s|
        s.add_row(["\n=CMD|calc", Oxcel.link("https://example.com", '=HYPERLINK("evil")')])
        s.add_row(["Col1", "Col2"])
        s.add_row([1, 2])
        s.add_table(1, 0, 2, 1, headers: ["=1+1", "Val"])
      end
    end

    rows = Oxcel.read(StringIO.new(bytes), coerce_integers: true)
    assert_equal "'\n=CMD|calc", rows[0][0]
    assert_equal %('=HYPERLINK("evil")), rows[0][1]
    assert_equal "'=1+1", rows[1][0]

    tmpl = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("T") { |s| s.add_row(["{{val}}"]) }
    end
    out = Oxcel::Template.render_bytes(tmpl, { val: "\n=1+1" }, escape_formulas: true)
    assert_equal [["'\n=1+1"]], Oxcel.read(StringIO.new(out))
  end

  def test_round5_and_6_template_rewrites_summary_total_formulas_and_preserves_tab_space
    tmpl = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("Invoice") do |s|
        s.add_row(["TopSum", Oxcel.formula("=SUM(B3:B3)"), "{{tabbed}}"])
        s.add_row(%w[Item Price Note])
        s.add_row(["{{items.name}}", "{{items.price}}", Oxcel.formula("=B3*1")])
        s.add_row(["Total", Oxcel.formula("=SUM(B3:B3)"), Oxcel.formula('="B4"&B4')])
        s.add_row(["Tax", Oxcel.formula("=B4*0.1"), Oxcel.formula("=B4*Rates!B4")])
      end
    end

    rendered = Oxcel::Template.render_bytes(
      tmpl,
      {
        tabbed: "\tindented\t",
        items: [
          { name: "A", price: 100 },
          { name: "B", price: 200 },
          { name: "C", price: 300 }
        ]
      }
    )

    sheet_xml = read_zip_entry(rendered, "xl/worksheets/sheet1.xml")
    assert_includes sheet_xml, 'xml:space="preserve">' + "\tindented\t"

    Oxcel.open_bytes(rendered) do |reader|
      formulas = reader.formulas("Invoice")
      assert_equal "SUM(B3:B5)", formulas[[0, 1]]
      assert_equal "B3*1", formulas[[2, 2]]
      assert_equal "B4*1", formulas[[3, 2]]
      assert_equal "B5*1", formulas[[4, 2]]
      assert_equal "SUM(B3:B5)", formulas[[5, 1]]
      assert_equal '"B4"&B6', formulas[[5, 2]]
      assert_equal "B6*0.1", formulas[[6, 1]]
      assert_equal "B6*Rates!B4", formulas[[6, 2]]
    end
  end

  def test_round7_styles_validation_and_caxlsx_builtin_num_fmt
    require "oxcel/compat/caxlsx"

    assert_raises(ArgumentError) { Oxcel.to_bytes { |wb| wb.add_style(font_size: -10) } }
    assert_raises(ArgumentError) { Oxcel.to_bytes { |wb| wb.add_style(font_size: Float::NAN) } }
    assert_raises(ArgumentError) { Oxcel.to_bytes { |wb| wb.add_style(font_size: 500) } }
    assert_raises(ArgumentError) { Oxcel.to_bytes { |wb| wb.add_sheet("S") { |s| s.column_width(0, -1) } } }
    assert_raises(ArgumentError) { Oxcel.to_bytes { |wb| wb.add_sheet("S") { |s| s.column_width(0, Float::NAN) } } }
    assert_raises(ArgumentError) { Oxcel.to_bytes { |wb| wb.add_sheet("S") { |s| s.row_height(0, -1) } } }
    assert_raises(ArgumentError) { Oxcel.to_bytes { |wb| wb.add_sheet("S") { |s| s.row_height(0, Float::INFINITY) } } }
    assert_raises(ArgumentError) { Oxcel.to_bytes { |wb| wb.add_sheet("S") { |s| s.page_setup(fit_to_pages: [1]) } } }
    assert_raises(ArgumentError) { Oxcel.to_bytes { |wb| wb.add_sheet("S") { |s| s.page_setup(repeat_rows: [0]) } } }

    png_1x1 = "\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x02\x00\x00\x00\x90wS\xde\x00\x00\x00\x0cIDATx\x9cc\xf8\xcf\xc0\x00\x00\x03\x01\x01\x00\x18\xdd\x8d\xb0\x00\x00\x00\x00IEND\xaeB`\x82".b
    assert_raises(ArgumentError) do
      Oxcel.to_bytes { |wb| wb.add_sheet("S") { |s| s.add_image(0, 0, png_1x1, scale_width: -1.0) } }
    end
    assert_raises(ArgumentError) do
      Oxcel.to_bytes { |wb| wb.add_sheet("S") { |s| s.add_image(0, 0, png_1x1, scale_height: Float::NAN) } }
    end

    pkg = Oxcel::Compat::Caxlsx::Package.new
    pkg.workbook.add_worksheet(name: "Fmt") do |sheet|
      dist_style = pkg.workbook.styles.add_style(
        num_fmt: 4,
        alignment: { horizontal: :distributed }
      )
      sheet.add_row([1234.56], style: dist_style)
    end
    bytes = pkg.to_stream.read
    styles_xml = read_zip_entry(bytes, "xl/styles.xml")
    assert_includes styles_xml, 'horizontal="distributed"'
    assert_includes styles_xml, "#,##0.00"
  end

  def test_round8_rails_renderer_filename_case_sanitization_and_disposition
    require "oxcel/rails"

    captured = nil
    fake_renderers = Module.new do
      define_singleton_method(:add) do |key, &block|
        @handlers ||= {}
        @handlers[key] = block
      end
      define_singleton_method(:handler) { |key| @handlers[key] }
    end
    controller_host = Class.new do
      attr_reader :sent

      def send_data(bytes, **opts)
        @sent = { bytes: bytes, opts: opts }
      end
    end

    orig_ac = Object.const_get(:ActionController) if Object.const_defined?(:ActionController)
    stub_ac = Module.new
    stub_ac.const_set(:Renderers, fake_renderers)
    Object.const_set(:ActionController, stub_ac) unless orig_ac
    begin
      Oxcel::Rails.install!
      handler = fake_renderers.handler(:xlsx)
      host = controller_host.new
      host.instance_exec(
        "report",
        { filename: "Q4\r\nReport.XLSX", disposition: "inline", builder: ->(wb) { wb.add_sheet("S") { |s| s.add_row([1]) } } },
        &handler
      )
      captured = host.sent
    ensure
      Object.send(:remove_const, :ActionController) unless orig_ac
    end

    assert_equal "Q4Report.XLSX", captured[:opts][:filename]
    assert_equal "inline", captured[:opts][:disposition]
    assert_equal [[1]], Oxcel.read(StringIO.new(captured[:bytes]), coerce_integers: true)
  end

  def test_round9_schema_zenkaku_space_diff_nan_and_testing_eof_rewind
    schema = Class.new do
      include Oxcel::Schema

      column :name, strip: true, required: true
      column :price, type: :decimal, strip_commas: true, strip_currency: true
    end
    bytes = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("S") do |s|
        s.add_row(%w[name price])
        s.add_row(["　山田　", "￥　2,500.25"])
        s.add_row(["　", nil])
      end
    end
    result = schema.import(StringIO.new(bytes))
    assert result.valid?, result.to_s
    assert_equal 1, result.valid_count
    assert_equal "山田", result.rows[0][:name]
    assert_equal BigDecimal("2500.25"), result.rows[0][:price]

    assert Oxcel::Diff.send(:values_equal?, Float::NAN, Float::NAN, tolerance: 0.0)

    sio = StringIO.new(bytes)
    sio.read
    assert sio.eof?
    assert_xlsx_sheet(sio, "S")
    assert_xlsx_sheet(sio, "S")
  end

  def test_round10_cli_subcommand_help_writes_to_stdout_without_exit
    %w[inspect head diff to-csv].each do |subcmd|
      out = StringIO.new
      err = StringIO.new
      code = Oxcel::CLI.run([subcmd, "--help"], stdout: out, stderr: err)
      assert_equal 0, code
      assert_includes out.string, "Usage: oxcel #{subcmd}"
      assert_equal "", err.string
    end
  end

  def test_post_audit_template_deleted_row_ref_multi_table_empty_array_and_missing_cell_r
    empty_tbl = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("Inv") do |s|
        s.add_row(%w[Item Price])
        s.add_row(["{{items.name}}", "{{items.price}}"])
        s.add_row(["Total", Oxcel.formula("=SUM(B2:B2)")])
      end
    end
    out_empty = Oxcel::Template.render_bytes(empty_tbl, { items: [] })
    assert_valid_xlsx(out_empty)
    Oxcel.open_bytes(out_empty) do |reader|
      assert_equal "SUM(#REF!)", reader.formulas("Inv")[[1, 1]]
    end

    two_tbl = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("Two") do |s|
        s.add_row(["Table1"])
        s.add_row(["{{t1.name}}", "{{t1.val}}"])
        s.add_row(["Discount", 0.1])
        s.add_row(["{{t2.name}}", "{{t2.val}}", Oxcel.formula("=B4*(1-$B$3)"), Oxcel.formula("=SUM(B$4:B4)")])
      end
    end
    out_two = Oxcel::Template.render_bytes(
      two_tbl,
      {
        t1: [{ name: "A", val: 1 }, { name: "B", val: 2 }, { name: "C", val: 3 }],
        t2: [{ name: "X", val: 100 }, { name: "Y", val: 200 }]
      }
    )
    assert_valid_xlsx(out_two)
    Oxcel.open_bytes(out_two) do |reader|
      formulas = reader.formulas("Two")
      assert_equal "B6*(1-$B$5)", formulas[[5, 2]]
      assert_equal "SUM(B$6:B6)", formulas[[5, 3]]
      assert_equal "B7*(1-$B$5)", formulas[[6, 2]]
      assert_equal "SUM(B$6:B7)", formulas[[6, 3]]
    end

    scalar_arr_tmpl = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("S") { |s| s.add_row(["Tags: {{tags}}", "{{tags}}"]) }
    end
    out_tags = Oxcel::Template.render_bytes(scalar_arr_tmpl, { tags: [] })
    assert_equal [["Tags: "]], Oxcel.read(StringIO.new(out_tags))

    no_r_xml = <<~XML
      <?xml version="1.0" encoding="UTF-8"?>
      <worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
        <sheetData>
          <row r="1">
            <c t="inlineStr"><is><t>{{a}}</t></is></c>
            <c t="inlineStr"><is><t>{{b}}</t></is></c>
          </row>
        </sheetData>
      </worksheet>
    XML
    no_r_tmpl = replace_zip_entry(scalar_arr_tmpl, "xl/worksheets/sheet1.xml", no_r_xml)
    out_no_r = Oxcel::Template.render_bytes(no_r_tmpl, { a: "First", b: "Second" })
    assert_equal [%w[First Second]], Oxcel.read(StringIO.new(out_no_r))
  end

  def test_adversarial_edge_cases_across_writer_schema_diff_template_and_caxlsx
    require "oxcel/compat/caxlsx"

    wb = Oxcel::Workbook.new(constant_memory: false)
    assert_raises(ArgumentError) { wb.add_sheet("Bad/Name") }
    assert_raises(ArgumentError) { wb.add_sheet("'Leading") }
    assert_raises(ArgumentError) { wb.add_sheet("A" * 32) }
    good = wb.add_sheet("Good")
    assert_raises(ArgumentError) { wb.add_sheet("good") }
    good.add_row(["ok"])
    wb_bytes = wb.to_bytes
    assert_equal ["Good"], Oxcel.sheet_names(StringIO.new(wb_bytes))
    assert_equal [["ok"]], Oxcel.read(StringIO.new(wb_bytes), sheet: "Good")

    assert_raises(ArgumentError) { Oxcel.to_bytes { |w| w.add_style(rotation: 200) } }
    assert_raises(ArgumentError) { Oxcel.to_bytes { |w| w.add_style(rotation: -91) } }
    rot_ok = Oxcel.to_bytes do |w|
      s1 = w.add_style(rotation: 45)
      s2 = w.add_style(rotation: 270)
      w.add_sheet("R") { |sh| sh.add_row(["a", "b"], styles: [s1, s2]) }
    end
    assert_xlsx_sheet(rot_ok, "R")

    long_schema = Class.new do
      include Oxcel::Schema

      column :status,
             header: "これは三十二文字を確実に超えるとてもとても長いヘッダー名称ですテスト",
             in: (1..6).map { |i| "非常に長いステータス選択肢の説明文サンプルテキスト項目番号#{i}" * 3 }
    end
    long_tpl = long_schema.template_bytes
    assert long_tpl.bytesize > 0

    d1 = Oxcel.to_bytes(constant_memory: false) do |w|
      w.add_sheet("S") do |s|
        s.add_row([1, 2, Oxcel.formula("=A1+B1")])
        s.add_row([3, 4, Oxcel.formula("=A2+B2")])
        s.add_row([5, 6, Oxcel.formula("=A3+B3")])
      end
    end
    d2 = Oxcel.to_bytes(constant_memory: false) do |w|
      w.add_sheet("S") do |s|
        s.add_row([10, 20, Oxcel.formula("=A1*B1")])
        s.add_row([30, 40, Oxcel.formula("=A2*B2")])
        s.add_row([50, 60, Oxcel.formula("=A3*B3")])
      end
    end
    Oxcel.open_bytes(d1) do |r1|
      Oxcel.open_bytes(d2) do |r2|
        diff = Oxcel.diff(r1, r2, max_diffs: 1, check_formulas: true, check_merged: true)
        assert diff.truncated?
        assert_equal 1, diff.differences.size
        assert_equal 1, diff.formula_differences.size
        full_diff = Oxcel.diff(r1, r2, max_diffs: nil, check_formulas: true, check_merged: true)
        refute full_diff.truncated?
        assert_equal 3, full_diff.formula_differences.size
        assert_equal 3, r1.read("S").size
        assert_equal 3, r2.read("S").size
      end
      same_diff = Oxcel.diff(r1, r1)
      assert same_diff.identical?
    end

    base = Oxcel.to_bytes(constant_memory: false) { |w| w.add_sheet("S") { |s| s.add_row(["x"]) } }
    sq_xml = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>" \
             "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">" \
             "<sheetData><row r='1'><c r='A1' t='inlineStr'><is><t>{{name}}</t></is></c></row></sheetData></worksheet>"
    sq_tmpl = replace_zip_entry(base, "xl/worksheets/sheet1.xml", sq_xml)
    sq_out = Oxcel::Template.render_bytes(sq_tmpl, { name: "SingleQuote" })
    assert_equal [["SingleQuote"]], Oxcel.read(StringIO.new(sq_out))

    oob_name_tmpl = Oxcel.to_bytes(constant_memory: false) do |w|
      w.add_sheet("S") do |s|
        s.add_row(["{{items.name}}", "{{items.v}}"])
        s.add_row(["Total", Oxcel.formula("=SUM(B1:B1)+ZZZ2")])
      end
    end
    oob_out = Oxcel::Template.render_bytes(oob_name_tmpl, { items: [{ name: "A", v: 1 }, { name: "B", v: 2 }] })
    assert_equal "SUM(B1:B2)+ZZZ2", Oxcel.open_bytes(oob_out) { |r| r.formulas("S") }[[2, 1]]

    pkg = Oxcel::Compat::Caxlsx::Package.new(constant_memory: false)
    pkg.workbook.add_worksheet(name: "S") do |sh|
      sh.add_row(["Only"])
      sh.merge_cells("A1")
      sh.merge_cells("A1:A1")
    end
    assert_equal [["Only"]], Oxcel.read(StringIO.new(pkg.to_stream.read))
  end

  def test_twenty_two_additional_edge_case_regressions
    require "oxcel/compat/caxlsx"
    require "oxcel/compat/roo"

    nested_bytes = Oxcel.to_bytes(constant_memory: false) do |wb|
      st = wb.add_style(bold: true)
      wb.add_sheet("S") do |s|
        s.add_row([Oxcel.cell(Oxcel.cell("Nested", style: st)), Complex(1, 2)])
      end
    end
    assert_equal [["Nested", "1+2i"]], Oxcel.read(StringIO.new(nested_bytes))

    assert_raises(ArgumentError) do
      Oxcel.to_bytes(constant_memory: false) do |wb|
        st = wb.add_style(bold: true)
        wb.add_sheet("S") do |s|
          s.add_row([1])
          s.add_conditional_format(0, 0, 0, 0, type: :cell, criteria: :greater_than, value: Float::NAN, style: st)
        end
      end
    end

    assert_raises(ArgumentError) { Oxcel.to_bytes { |wb| wb.add_style(indent: 251) } }
    border_bytes = Oxcel.to_bytes do |wb|
      st = wb.add_style(border: :none, border_bottom: :dash_dot, underline: :none, indent: 2)
      wb.add_sheet("S") { |s| s.add_row(["ok"], style: st) }
    end
    assert_xlsx_sheet(border_bytes, "S")

    auto_wb = Oxcel.to_bytes do |wb|
      wb.add_sheet { |s| s.add_row([1]) }
      wb.add_sheet { |s| s.add_row([2]) }
      wb.add_sheet("Sheet3") { |s| s.add_row([3]) }
      wb.add_sheet { |s| s.add_row([4]) }
    end
    assert_equal %w[Sheet1 Sheet2 Sheet3 Sheet4], Oxcel.sheet_names(StringIO.new(auto_wb))

    assert_raises(ArgumentError) do
      Oxcel.to_bytes { |wb| wb.add_sheet("S") { |s| s.add_row([1], styles: "bad") } }
    end

    tmpl_base = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("S") { |s| s.add_row(["{{a}}", "{{items.tags}}"]) }
    end
    tmpl_out = Oxcel::Template.render_bytes(
      tmpl_base,
      { a: Complex(3, 4), items: [{ tags: %w[x y] }] }
    )
    assert_equal [["3+4i", "x, y"]], Oxcel.read(StringIO.new(tmpl_out))

    si_tmpl = build_zip_bytes(
      "[Content_Types].xml" =>
        '<?xml version="1.0" encoding="UTF-8"?>' \
        '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">' \
        '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>' \
        '<Default Extension="xml" ContentType="application/xml"/>' \
        '<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>' \
        '<Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>' \
        '<Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/>' \
        "</Types>",
      "_rels/.rels" =>
        '<?xml version="1.0" encoding="UTF-8"?>' \
        '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' \
        '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>' \
        "</Relationships>",
      "xl/workbook.xml" =>
        '<?xml version="1.0" encoding="UTF-8"?>' \
        '<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">' \
        '<sheets><sheet name="S" sheetId="1" r:id="rId1"/></sheets></workbook>',
      "xl/_rels/workbook.xml.rels" =>
        '<?xml version="1.0" encoding="UTF-8"?>' \
        '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' \
        '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>' \
        '<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/>' \
        "</Relationships>",
      "xl/sharedStrings.xml" =>
        '<?xml version="1.0" encoding="UTF-8"?>' \
        '<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="2" uniqueCount="2"><si/><si><t>{{name}}</t></si></sst>',
      "xl/worksheets/sheet1.xml" =>
        '<?xml version="1.0" encoding="UTF-8"?>' \
        '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="s"><v>1</v></c></row></sheetData></worksheet>'
    )
    si_out = Oxcel::Template.render_bytes(StringIO.new(si_tmpl), { name: "AfterEmptySi" })
    assert_equal [["AfterEmptySi"]], Oxcel.read(StringIO.new(si_out))

    lying_dim = replace_zip_entry(
      border_bytes,
      "xl/worksheets/sheet1.xml",
      '<?xml version="1.0" encoding="UTF-8"?>' \
      '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">' \
      '<dimension ref="C1:C2"/><sheetData>' \
      '<row r="1"><c r="C1" t="inlineStr"><is><t>H_C</t></is></c></row>' \
      '<row r="2"><c r="A2" t="inlineStr"><is><t>V_A</t></is></c><c r="C2" t="inlineStr"><is><t>V_C</t></is></c></row>' \
      "</sheetData></worksheet>"
    )
    assert_equal(
      [[nil, nil, "H_C"], ["V_A", nil, "V_C"]],
      Oxcel.each_row(StringIO.new(lying_dim)).to_a
    )

    sc = Class.new do
      include Oxcel::Schema

      column :d, type: :date, min: Time.utc(2025, 1, 1)
      column :dt, type: :datetime, min: Date.new(2025, 1, 1)
      column :amt, type: :decimal, min: BigDecimal("10.5"), max: BigDecimal("99.5")
    end
    note_xml = read_zip_entry(sc.template_bytes, "xl/comments1.xml")
    assert_includes note_xml, "Range: 10.5..99.5"

    sc_upload = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("S") do |s|
        s.add_row(%w[d dt amt])
        s.add_row([Date.new(2025, 2, 1), Time.utc(2025, 2, 1, 12, 0, 0), "25.5"])
        s.add_row(["123", "123", "25.5"])
      end
    end
    sc_res = sc.import(StringIO.new(sc_upload))
    assert_equal 1, sc_res.valid_count
    assert_equal 2, sc_res.error_count
    assert_equal %w[A3 B3], sc_res.errors.map(&:cell_ref)

    pkg = Oxcel::Compat::Caxlsx::Package.new(constant_memory: false)
    pkg.workbook.add_worksheet do |sh|
      st = pkg.workbook.styles.add_style(num_fmt: nil, fg_color: "", border: :none, u: :none)
      sh.add_row(["false", "0", "true"], types: %i[boolean boolean boolean], style: st)
    end
    pkg.workbook.add_worksheet { |sh| sh.add_row(["second"]) }
    cax_bytes = pkg.to_stream.read
    assert_equal %w[Sheet1 Sheet2], Oxcel.sheet_names(StringIO.new(cax_bytes))
    assert_equal [[false, false, true]], Oxcel.read(StringIO.new(cax_bytes), sheet: "Sheet1")

    roo_bytes = Oxcel.to_bytes { |wb| wb.add_sheet("S") { |s| s.add_row(["　Name　"]); s.add_row(["　Alice　"]) } }
    roo = Oxcel::Compat::Roo::Excelx.new(StringIO.new(roo_bytes))
    assert_equal [["Name"], ["Alice"]], roo.parse(clean: true)
    assert_raises(ArgumentError) { roo.each_row_streaming(max_rows: -1).to_a }
    roo.close

    assert_raises(ArgumentError) { Oxcel::A1.col_to_letters(1.5) }
    assert_raises(ArgumentError) { Oxcel::A1.format_cell(1.5, 0) }
    assert_raises(ArgumentError) { Oxcel.diff(StringIO.new(border_bytes), StringIO.new(border_bytes), tolerance: -1) }
    assert_raises(ArgumentError) { Oxcel.diff(StringIO.new(border_bytes), StringIO.new(border_bytes), tolerance: Float::NAN) }

    ml_bytes = Oxcel.to_bytes { |wb| wb.add_sheet("S") { |s| s.add_row(%w[A B]); s.add_row(["Line1\nLine2", "OK"]) } }
    Tempfile.create(["cli_ml", ".xlsx"]) do |tf|
      File.binwrite(tf.path, ml_bytes)
      out = StringIO.new
      err = StringIO.new
      assert_equal 0, Oxcel::CLI.run(["head", tf.path], stdout: out, stderr: err)
      assert_equal 3, out.string.lines.size
      assert_includes out.string, 'Line1\nLine2'
      assert_equal 2, Oxcel::CLI.run(["diff", "--tolerance", "-1", tf.path, tf.path], stdout: StringIO.new, stderr: err)
    end
  end

  def test_round2_rust_reader_writer_format_rich_template_fixes
    assert_raises(TypeError) { Oxcel.send(:const_get, :NativeReader).allocate }
    assert_raises(TypeError) { Oxcel.send(:const_get, :NativeWriter).allocate }

    base = Oxcel.to_bytes(constant_memory: false) { |w| w.add_sheet("S") { |s| s.add_row(["x"]) } }
    iso_and_offset_xml = '<?xml version="1.0" encoding="UTF-8"?>' \
                         '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">' \
                         '<sheetData>' \
                         '<row r="1"><c r="C1" t="d"><v>2026-12-06</v></c><c r="D1" t="d"><v>2026-12-06T14:30:00Z</v></c></row>' \
                         '</sheetData></worksheet>'
    iso_bytes = replace_zip_entry(base, "xl/worksheets/sheet1.xml", iso_and_offset_xml)
    iso_rows = Oxcel.read(StringIO.new(iso_bytes), format: ".XLSX")
    assert_equal [[Date.new(2026, 12, 6), Time.utc(2026, 12, 6, 14, 30, 0)]], iso_rows

    ooo_xml = '<?xml version="1.0" encoding="UTF-8"?>' \
              '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">' \
              '<sheetData><row r="3"><c r="A3"><v>1</v></c></row><row r="1"><c r="A1"><v>2</v></c></row></sheetData></worksheet>'
    ooo_bytes = replace_zip_entry(base, "xl/worksheets/sheet1.xml", ooo_xml)
    assert_raises(Oxcel::Error) { Oxcel.each_row(StringIO.new(ooo_bytes)).to_a }

    wb = Oxcel::Workbook.new(constant_memory: false, escape_formulas: true)
    assert_raises(ArgumentError) { wb.add_style(indent: -1) }
    assert_raises(ArgumentError) { wb.add_style(rotation: 999) }
    assert_raises(ArgumentError) { wb.add_sheet("Bad\x01Name") }

    s = wb.add_sheet("S")
    empty_fmt = wb.add_style(num_format: "")
    s.add_row([Date.new(2026, 12, 6), "\x01=CMD|'/C calc'!A0"], style: empty_fmt)
    bold = wb.add_style(bold: true)
    s.add_row([Oxcel.rich_text([["OnlyOne", bold]])])
    assert_raises(ArgumentError) { s.write_cell(0, 0, Float::NAN) }
    assert_raises(ArgumentError) { s.write_cell(0, 0, Float::INFINITY) }
    assert_raises(ArgumentError) { s.add_table(3, 0, 1, 1) }
    assert_raises(ArgumentError) { s.add_chart(0, 5, type: :column, series: []) }
    assert_raises(ArgumentError) { s.add_chart(0, 5, type: :column, series: [{ values: "S!$A$1:$A$2" }], width: 0) }
    assert_raises(ArgumentError) { s.add_conditional_format(3, 0, 1, 1, type: :cell, criteria: :greater_than, value: 1) }
    assert_raises(ArgumentError) { s.add_dropdown(3, 0, 1, 1, %w[A B]) }
    assert_raises(ArgumentError) { s.page_setup(fit_to_pages: [0, 0]) }
    s.page_setup(orientation: :LANDSCAPE, fit_to_pages: [1, 0])
    out_bytes = wb.to_bytes
    rows = Oxcel.read(StringIO.new(out_bytes))
    assert_equal Date.new(2026, 12, 6), rows[0][0]
    assert_equal "'\x01=CMD|'/C calc'!A0", rows[0][1]
    assert_equal "OnlyOne", rows[1][0]

    shared_tpl_xml = '<?xml version="1.0" encoding="UTF-8"?>' \
                     '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">' \
                     '<dimension ref="A1:C4"/>' \
                     '<sheetData>' \
                     '<row r="1"><c r="A1" t="inlineStr"><is><t>{{items.name}}</t></is></c><c r="B1" t="inlineStr"><is><t>{{items.v}}</t></is></c></row>' \
                     '<row r="2"><c r="A2" t="inlineStr"><is><t>Total</t></is></c><c r="B2"><f t="shared" ref="B2:B3" si="0">SUM(B1:B1)</f></c></row>' \
                     '<row r="3"><c r="A3" t="inlineStr"><is><t>Copy</t></is></c><c r="B3"><f t="shared" si="0"/></c></row>' \
                     '<row r="4"><c r="A4" t="inlineStr"><is><t>AllRows</t></is></c><c r="B4"><f>SUM(2:3)+SUM(B3:B2)</f></c></row>' \
                     '</sheetData>' \
                     '<hyperlinks><hyperlink ref="A2" r:id="rId1"/></hyperlinks>' \
                     '</worksheet>'
    shared_tpl = replace_zip_entry(base, "xl/worksheets/sheet1.xml", shared_tpl_xml)
    rendered_tpl = Oxcel::Template.render_bytes(shared_tpl, { items: [{ name: "X", v: 10 }, { name: "Y", v: 20 }] })
    sheet_xml_out = read_zip_entry(rendered_tpl, "xl/worksheets/sheet1.xml")
    wb_xml_out = read_zip_entry(rendered_tpl, "xl/workbook.xml")
    assert_includes sheet_xml_out, '<hyperlink ref="A3"'
    assert_includes sheet_xml_out, "SUM(3:4)+SUM(B4:B3)"
    assert_includes wb_xml_out, 'fullCalcOnLoad="1"'
    formulas_out = Oxcel.open_bytes(rendered_tpl) { |r| r.formulas("S") }
    assert_equal "SUM(B1:B2)", formulas_out[[2, 1]]
    assert_equal "SUM(B3:B3)", formulas_out[[3, 1]]

    shrink_tpl = replace_zip_entry(
      base,
      "xl/worksheets/sheet1.xml",
      '<?xml version="1.0" encoding="UTF-8"?>' \
      '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">' \
      '<dimension ref="A1:A3"/>' \
      '<sheetData>' \
      '<row r="1"><c r="A1" t="inlineStr"><is><t>Header</t></is></c></row>' \
      '<row r="2"><c r="A2" t="inlineStr"><is><t>{{items.name}}</t></is></c></row>' \
      '<row r="3"><c r="A3" t="inlineStr"><is><t>{{items.name}}</t></is></c></row>' \
      '</sheetData></worksheet>'
    )
    shrunk = Oxcel::Template.render_bytes(shrink_tpl, { items: [] })
    assert_valid_xlsx(shrunk)
    assert_includes read_zip_entry(shrunk, "xl/worksheets/sheet1.xml"), '<dimension ref="A1:A1"/>'
  end

  def test_round2_ruby_core_and_schema_resource_fixes
    wb = Oxcel::Workbook.new(constant_memory: false)
    assert_raises(TypeError) { wb.dup }
    style_hash = { bold: true, "italic" => false }
    s1 = wb.add_style(**style_hash.transform_keys(&:to_sym))
    assert_equal({ bold: true, "italic" => false }, style_hash)
    s2 = wb.add_style(bold: true, italic: false)
    assert_equal s1, s2

    sheet = wb.add_sheet("S")
    assert_raises(TypeError) { sheet.dup }
    bm_err = assert_raises(Oxcel::Error) { sheet.add_image(0, 0, "BM_nonexistent_logo.png") }
    refute_includes bm_err.message, "Unknown image type"

    seg = ["hello", s1]
    rt = Oxcel.rich_text([seg])
    seg[0] = "mutated"
    assert_equal "hello", rt.to_s
    assert_equal "Docs", Oxcel.link("https://example.com", "Docs").to_s
    assert_equal "https://example.com", Oxcel.link("https://example.com").to_s
    assert_equal "42", Oxcel.cell(42, style: s1).to_s

    assert_raises(ArgumentError) { Oxcel::A1.format_cell(1_048_576, 0) }
    assert_raises(ArgumentError) { Oxcel::A1.parse_cell("XFE1") }
    assert_raises(ArgumentError) { Oxcel::A1.letters_to_col("XFE") }
    assert_raises(ArgumentError) { Oxcel.formula("   ") }

    raw_bytes = wb.to_bytes
    utf8_bytes = raw_bytes.dup.force_encoding(Encoding::UTF_8)
    Oxcel.open_bytes(utf8_bytes) do |r|
      assert_raises(TypeError) { r.dup }
      assert_equal ["S"], r.sheet_names
    end

    cyclic = {}
    cyclic[:self] = cyclic
    assert_raises(ArgumentError) { Oxcel::Template.render_bytes(utf8_bytes, cyclic) }

    schema_cls = Class.new do
      include Oxcel::Schema

      header_row 3
      col = column :amount, type: :integer, normalize_zenkaku: true, strip_commas: true
      column :code, in: (1..500).map { |i| "CODE_#{format('%04d', i)}_" + ("X" * 70) }
      column :when_date, type: :date
      raise "expected Column" unless col.is_a?(Oxcel::Schema::Column)
    end
    tpl_bytes = schema_cls.template_bytes(sample_rows: [{ amount: 100, code: "CODE_0001_" + ("X" * 70), when_date: Date.new(2026, 12, 6) }])
    roundtrip = schema_cls.import(StringIO.new(tpl_bytes))
    assert roundtrip.valid?, roundtrip.to_s
    assert_equal 3, roundtrip.header_row_number
    assert_equal 100, roundtrip.rows[0][:amount]

    zen_bytes = Oxcel.to_bytes do |w|
      w.add_sheet("S") do |sh|
        sh.add_row(["title"])
        sh.add_row(["subtitle"])
        sh.add_row(%w[amount when_date])
        sh.add_row(["－１，２３４", "2026-12-06"])
      end
    end
    zen_res = schema_cls.import(StringIO.new(zen_bytes))
    assert zen_res.valid?, zen_res.to_s
    assert_equal(-1234, zen_res.rows[0][:amount])
    assert_equal Date.new(2026, 12, 6), zen_res.rows[0][:when_date]

    res_cls = Class.new do
      include Oxcel::Exporter

      escape_formulas true
      autofilter true
      col = column :val
      raise "expected Column" unless col.is_a?(Oxcel::Exporter::Column)

      after_write do |sh|
        sh.add_row(["Total"])
      end
    end
    res_wb = Oxcel::Workbook.new(constant_memory: false, escape_formulas: false)
    res_cls.new([{ val: "=1+1" }]).write_to(res_wb)
    res_bytes = res_wb.to_bytes
    assert_equal [["val"], ["'=1+1"], ["Total"]], Oxcel.read(StringIO.new(res_bytes))
    assert_includes read_zip_entry(res_bytes, "xl/worksheets/sheet1.xml"), 'autoFilter ref="A1:A2"'
  end

  def test_round2_diff_cli_rails_testing_compat_fixes
    a = Oxcel.to_bytes { |w| w.add_sheet("S") { |s| s.add_row([2**53, 1]) } }
    b = Oxcel.to_bytes { |w| w.add_sheet("S") { |s| s.add_row([(2**53) + 1, 2]) } }

    zero_diff = Oxcel.diff(StringIO.new(a), StringIO.new(b), max_diffs: 0)
    assert zero_diff.different?
    assert zero_diff.truncated?
    assert_empty zero_diff.differences
    assert_includes zero_diff.summary, "truncated"

    same_io = StringIO.new(a)
    assert Oxcel.diff(same_io, same_io).identical?

    big_a = Oxcel.to_bytes { |w| w.add_sheet("S") { |s| s.add_row([1]) } }
    big_b = Oxcel.to_bytes { |w| w.add_sheet("S") { |s| s.add_row([2]) } }
    assert Oxcel::Diff.send(:values_equal?, 2**53, (2**53) + 1, tolerance: 0.001) == false

    closed_r = Oxcel::Reader.from_bytes(big_a)
    closed_r.close
    assert_raises(Oxcel::ClosedWorkbookError) { Oxcel.diff(closed_r, closed_r) }

    chart_xml = read_zip_entry(big_b, "xl/workbook.xml")
    assert chart_xml.include?("<sheet ")

    Tempfile.create(["cli_r2", ".xlsx"]) do |tf|
      File.binwrite(tf.path, Oxcel.to_bytes { |w| w.add_sheet("S") { |s| s.add_row(["A", "B"]); s.add_row(["x\u202ey\u2028z", "⭐"]) } })
      out = StringIO.new
      err = StringIO.new
      assert_equal 2, Oxcel::CLI.run(["head", "-n", "0", "-s", "NoSuchSheet", tf.path], stdout: out, stderr: err)
      out2 = StringIO.new
      assert_equal 0, Oxcel::CLI.run(["head", tf.path], stdout: out2, stderr: err)
      assert_includes out2.string, '\u202e'
      assert_includes out2.string, '\u2028'
    end

    fake_renderers = Module.new do
      @handlers = {}
      def self.add(key, &blk)
        @handlers[key] = blk
      end

      def self.handler(key)
        @handlers[key]
      end
    end
    controller_host = Class.new do
      attr_reader :sent
      def send_data(bytes, **opts)
        @sent = { bytes: bytes, opts: opts }
      end
    end
    orig_ac = Object.const_get(:ActionController) if Object.const_defined?(:ActionController)
    stub_ac = Module.new
    stub_ac.const_set(:Renderers, fake_renderers)
    Object.const_set(:ActionController, stub_ac) unless orig_ac
    begin
      Oxcel::Rails.install!
      handler = fake_renderers.handler(:xlsx)
      host = controller_host.new
      pkg = Oxcel::Compat::Caxlsx::Package.new(constant_memory: false)
      pkg.workbook.add_worksheet(name: "S") { |sh| sh.add_row([1]) }
      host.instance_exec(pkg, { filename: "evil\x00.xlsx", status: :created }, &handler)
      assert_equal "evil.xlsx", host.sent[:opts][:filename]
      assert_equal :created, host.sent[:opts][:status]

      pkg2 = Oxcel::Compat::Caxlsx::Package.new(constant_memory: false)
      pkg2.workbook.add_worksheet(name: "S") { |sh| sh.add_row([2]) }
      host.instance_exec(pkg2, { filename: "/" }, &handler)
      assert_equal "export.xlsx", host.sent[:opts][:filename]

      assert_raises(ArgumentError) do
        host.instance_exec("report", {}, &handler)
      end
    ensure
      Object.send(:remove_const, :ActionController) unless orig_ac
    end

    utf8_xlsx = big_a.dup.force_encoding(Encoding::UTF_8)
    assert_xlsx_rows utf8_xlsx, [[1]], coerce_integers: true
    no_pos_io = Class.new do
      def initialize(bytes)
        @io = StringIO.new(bytes)
        @io.read
      end

      def read(*args)
        @io.read(*args)
      end

      def rewind
        @io.rewind
      end
    end.new(big_a)
    assert_xlsx_rows no_pos_io, [[1]], coerce_integers: true

    c1 = Oxcel::Compat::Roo::Cell.new("x", coordinate: [1, 1])
    c2 = Oxcel::Compat::Roo::Cell.new("x", coordinate: [2, 2])
    assert c1.eql?(c2)
    assert_equal c1.hash, c2.hash

    preamble_bytes = Oxcel.to_bytes do |w|
      w.add_sheet("S") do |s|
        s.add_row(["Report Title"])
        s.add_row(["Name", "Age"])
        s.add_row([" Alice ", 30])
      end
    end
    Tempfile.create(["roo_r2", ".xlsx"]) do |tf|
      File.binwrite(tf.path, preamble_bytes)
      res = Oxcel::Compat::Roo::Spreadsheet.open(tf.path, extension: ".XLSX") do |xlsx|
        assert_equal [{ name: "Alice", missing: nil }], xlsx.parse("clean" => true, "allow_missing_headers" => true, name: "Name", missing: "NoCol")
        assert_nil xlsx.each(name: "Name") { |_row| }
        xlsx
      end
      assert_raises(Oxcel::ClosedWorkbookError) { res.row(1) }
    end

    cax = Oxcel::Compat::Caxlsx::Package.new(constant_memory: false)
    cax.workbook.add_worksheet(name: "S") do |sh|
      st = cax.workbook.styles.add_style(
        u: :singleAccounting,
        alignment: { horizontal: :centerContinuous },
        border: { edges: :bottom, style: :thin }
      )
      cax.workbook.styles.add_style(border: false)
      sh.add_row([Oxcel.cell("42", style: st), 99], types: %i[integer integer])
      sh.merge_cells("B1:C1")
      sh.sheet_view.pane { |p| p.state = :frozen; p.y_split = 1 }
      sh.sheet_view.pane { |p| p.x_split = 2 }
      sh.add_data_validation("A2:A5", type: :list, formula1: "リスト!$A$1:$A$5")
      sh.add_data_validation("B2:B5", type: :list, formula1: "'Bob''s Sheet'!$A$1:$A$5")
    end
    cax_bytes = cax.to_stream.read
    cax_rows = Oxcel.read(StringIO.new(cax_bytes), coerce_integers: true)
    assert_equal 42, cax_rows[0][0]
    assert_equal 99, cax_rows[0][1]
    assert_equal [[0, 1, 0, 2]], Oxcel.open_bytes(cax_bytes) { |r| r.merged_regions("S") }
    cax_xml = read_zip_entry(cax_bytes, "xl/worksheets/sheet1.xml").force_encoding(Encoding::UTF_8)
    assert_includes cax_xml, 'xSplit="2"'
    assert_includes cax_xml, 'ySplit="1"'
    assert_includes cax_xml, "リスト!$A$1:$A$5"
    assert_includes cax_xml, "'Bob''s Sheet'!$A$1:$A$5"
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

  def replace_zip_entry(zip_bytes, target_name, new_content)
    Tempfile.create(["zip_patch", ".xlsx"]) do |tmp|
      tmp.binmode
      tmp.write(zip_bytes)
      tmp.flush
      Dir.mktmpdir do |dir|
        system("unzip", "-qq", tmp.path, "-d", dir, exception: true)
        File.binwrite(File.join(dir, target_name), new_content)
        out_path = File.join(dir, "patched.xlsx")
        Dir.chdir(dir) do
          entries = Dir.glob("**/*", File::FNM_DOTMATCH).reject { |p| File.directory?(p) || p == "patched.xlsx" || p.end_with?("/.", "/..") }
          system("zip", "-qq", "-r", out_path, *entries, exception: true)
        end
        File.binread(out_path)
      end
    end
  end
end
