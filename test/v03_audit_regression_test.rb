# frozen_string_literal: true

require "minitest/autorun"
require "bigdecimal"
require "date"
require "open3"
require "rbconfig"
require "stringio"
require "tempfile"
require "tmpdir"
require "oxcel"
require "oxcel/diff"
require "oxcel/rails"
require "oxcel/compat/roo"
require "oxcel/compat/caxlsx"
require_relative "support/ooxml_oracle"

class V03AuditRegressionTest < Minitest::Test
  include OoxmlOracle::Assertions
  def test_standalone_require_compat_and_diff
    lib_dir = File.expand_path("../lib", __dir__)
    [
      ["oxcel/compat/caxlsx", "Oxcel::Compat::Caxlsx::Package"],
      ["oxcel/compat/roo", "Oxcel::Compat::Roo::Spreadsheet"],
      ["oxcel/diff", "Oxcel::Diff::Result"]
    ].each do |req, const_expr|
      run_check = lambda do
        Open3.capture3(
          RbConfig.ruby,
          "-I#{lib_dir}",
          "-r#{req}",
          "-e",
          "print defined?(#{const_expr})"
        )
      end
      stdout, stderr, status =
        if defined?(Bundler) && Bundler.respond_to?(:with_unbundled_env)
          Bundler.with_unbundled_env(&run_check)
        else
          run_check.call
        end
      assert status.success?, "Failed to require #{req}: #{stderr}"
      assert_equal "constant", stdout
    end
  end

  def test_symbol_to_proc_and_parameters_like_object_in_exporter_and_schema
    item_struct = Struct.new(:name, :amount, keyword_init: true)
    params_class = Class.new do
      def initialize(hash)
        @hash = hash
      end

      def each_pair(&block)
        @hash.each_pair(&block)
      end

      def admin?
        !!@hash[:admin]
      end
    end

    exporter_class = Class.new do
      include Oxcel::Exporter

      column :name, &:name
      column :tag, if: :admin? do |_rec, label:|
        label
      end
      after_write(&:row_count)
    end

    params_obj = params_class.new(admin: true, label: "VIP")
    bytes = exporter_class.new([item_struct.new(name: "Alice", amount: 10)], params: params_obj).to_bytes
    rows = Oxcel.open_bytes(bytes).read(coerce_integers: true)
    assert_equal [%w[name tag], %w[Alice VIP]], rows

    schema_class = Class.new do
      include Oxcel::Schema

      column :qty, type: :integer, validate: :positive?.to_proc
    end

    input = Oxcel.to_bytes do |wb|
      wb.add_sheet("Data") do |s|
        s.add_row(["qty"])
        s.add_row([5])
        s.add_row([-1])
      end
    end

    result = schema_class.import(StringIO.new(input))
    assert result.invalid?
    assert_equal [{ qty: 5 }], result.rows
    assert_equal 1, result.error_count
  end

  def test_schema_date_coercion_and_decimal_safety
    schema_class = Class.new do
      include Oxcel::Schema

      column :d, type: :date
      column :dt, type: :datetime
      column :amt, type: :decimal
    end

    input = Oxcel.to_bytes do |wb|
      wb.add_sheet("Data") do |s|
        s.add_row(%w[d dt amt])
        s.add_row(["15/03/26", "2026-03-15T10:00:00+25:00", "12.50"])
        s.add_row(["15/03/2026", "15/03/2026 13:00 PM", "3.14"])
        s.add_row(["15/03/2026", "15/03/2026 00:00 AM", "2.00"])
        s.add_row(["15/03/2026", "2026-03-15T10:00:00+09:00", "9.99"])
      end
    end

    result = schema_class.import(StringIO.new(input))
    assert result.invalid?
    assert_equal 1, result.valid_count
    assert_equal Date.new(2026, 3, 15), result.rows.first[:d]
    assert_equal BigDecimal("9.99"), result.rows.first[:amt]
    assert_equal 4, result.error_count

    coercer = Oxcel::Schema.const_get(:Coercer)
    col = schema_class._oxcel_schema_columns.find { |c| c.name == :amt }
    val, err = coercer.coerce_value(Float::NAN, col)
    assert_nil val
    assert_equal "must be a decimal number", err

    val_inf, err_inf = coercer.coerce_value(Float::INFINITY, col)
    assert_nil val_inf
    assert_equal "must be a decimal number", err_inf

    val_rat, err_rat = coercer.coerce_value(Rational(1, 4), col)
    assert_nil err_rat
    assert_equal BigDecimal("0.25"), val_rat
  end

  def test_schema_max_errors_zero_default_coercion_and_optional_header_mismatch
    schema_class = Class.new do
      include Oxcel::Schema

      column :label, type: :string, required: false
      column :count, type: :integer, required: false, default: "10", min: 5
    end

    assert_raises(ArgumentError) { schema_class.import(StringIO.new(Oxcel.to_bytes), max_errors: -1) }
    assert_raises(ArgumentError) { schema_class.import(StringIO.new(Oxcel.to_bytes), max_errors: "5") }

    valid_bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Data") do |s|
        s.add_row(%w[label count])
        s.add_row(["row1", nil])
      end
    end
    valid_res = schema_class.import(StringIO.new(valid_bytes))
    assert valid_res.valid?
    assert_equal [{ label: "row1", count: 10 }], valid_res.rows

    bad_bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Data") do |s|
        s.add_row(["count"])
        s.add_row(["not_an_int"])
      end
    end
    zero_res = schema_class.import(StringIO.new(bad_bytes), max_errors: 0)
    assert zero_res.invalid?
    assert zero_res.truncated?
    assert_equal 0, zero_res.error_count
    assert_includes zero_res.summary, "Invalid (0+ error(s)"

    unmatched_bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Data") do |s|
        s.add_row(["completely_different"])
        s.add_row([1])
      end
    end
    unmatched_res = schema_class.import(StringIO.new(unmatched_bytes))
    assert unmatched_res.invalid?
    assert_equal 1, unmatched_res.error_count
    assert_includes unmatched_res.errors.first.message, "no matching headers"
  end

  def test_schema_header_row_upper_bound_and_in_validation
    assert_raises(ArgumentError) do
      Class.new do
        include Oxcel::Schema

        header_row Oxcel::A1::MAX_ROWS + 1
      end
    end

    assert_raises(ArgumentError) do
      Class.new do
        include Oxcel::Schema

        column :x, in: (1..)
      end
    end

    assert_raises(ArgumentError) do
      Class.new do
        include Oxcel::Schema

        column :x, in: (..10)
      end
    end

    assert_raises(ArgumentError) do
      Class.new do
        include Oxcel::Schema

        column :x, in: BigDecimal("1.0")..BigDecimal("2.0")
      end
    end

    assert_raises(ArgumentError) do
      Class.new do
        include Oxcel::Schema

        column :x, in: 1..20_000
      end
    end

    assert_raises(ArgumentError) do
      Class.new do
        include Oxcel::Schema

        column :x, in: 42
      end
    end
  end

  def test_exporter_skips_fast_pluck_on_includes_references_and_primary_key_nil
    record_struct = Struct.new(:id, :name, keyword_init: true)

    fake_relation_class = Class.new do
      include Enumerable

      attr_reader :includes_values, :references_values, :pluck_called, :find_each_called, :model

      def initialize(rows, includes_values: [], references_values: [], primary_key: "id")
        @rows = rows
        @includes_values = includes_values
        @references_values = references_values
        @pluck_called = false
        @find_each_called = false
        pk = primary_key
        @model = Struct.new(:primary_key, :column_names).new(pk, %w[id name])
      end

      def each(&block)
        @rows.each(&block)
      end

      def find_each(batch_size: 1000, &block)
        @find_each_called = true
        raise "find_each should not be called when primary_key is nil" if @model.primary_key.nil?

        @rows.each(&block)
      end

      def in_batches(of: 1000)
        @pluck_called = true
        yield self
      end

      def pluck(*cols)
        @pluck_called = true
        @rows.map { |r| cols.map { |c| r.public_send(c) } }
      end
    end

    exporter_class = Class.new do
      include Oxcel::Exporter

      fast_pluck true
      column :id
      column :name
    end

    rows = [record_struct.new(id: 1, name: "A")]

    rel_inc = fake_relation_class.new(rows, includes_values: [:orders])
    exporter_class.new(rel_inc).to_bytes
    refute rel_inc.pluck_called

    rel_ref = fake_relation_class.new(rows, references_values: [:orders])
    exporter_class.new(rel_ref).to_bytes
    refute rel_ref.pluck_called

    rel_no_pk = fake_relation_class.new(rows, primary_key: nil)
    bytes = exporter_class.new(rel_no_pk).to_bytes
    refute rel_no_pk.pluck_called
    refute rel_no_pk.find_each_called
    assert_equal [%w[id name], [1, "A"]], Oxcel.open_bytes(bytes).read(coerce_integers: true)
  end

  def test_diff_truncation_summary_and_format_normalization
    left = Oxcel.to_bytes do |wb|
      wb.add_sheet("S") do |s|
        s.add_row([1, Oxcel.formula("=1+1")])
        s.add_row([2, Oxcel.formula("=2+2")])
      end
    end
    right = Oxcel.to_bytes do |wb|
      wb.add_sheet("S") do |s|
        s.add_row([10, Oxcel.formula("=1+2")])
        s.add_row([2, Oxcel.formula("=2+3")])
      end
    end

    res = Oxcel.diff(StringIO.new(left), StringIO.new(right), max_diffs: 1, check_formulas: true)
    assert res.truncated?
    assert_includes res.summary, "1 cell difference(s)"
    refute_includes res.summary, "1+ (truncated) cell difference(s)"
    assert_includes res.summary, "1+ (truncated) formula difference(s)"

    same_io = StringIO.new(left)
    same = Oxcel.diff(same_io, same_io, format_left: :xlsx, format_right: "xlsx")
    assert same.identical?
  end

  def test_rails_renderer_accepts_io_with_read
    bytes = Oxcel.to_bytes { |wb| wb.add_sheet("S") { |s| s.add_row(["ok"]) } }
    io = StringIO.new(bytes)
    io.read(4)

    renderer = Oxcel::Rails.const_get(:Renderer)
    rendered, opts = renderer.prepare(io, {})
    assert_equal bytes, rendered
    assert_equal "export.xlsx", opts[:filename]
  end

  def test_compat_roo_parse_preserves_leading_empty_and_accepts_kwargs
    bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("S") do |s|
        s.add_row([nil, nil])
        s.add_row(["Alice", 30])
      end
    end

    Oxcel::Compat::Roo::Spreadsheet.open(StringIO.new(bytes), extension: :xlsx) do |xlsx|
      parsed = xlsx.parse(headers: %w[name age])
      assert_equal [{ "name" => nil, "age" => nil }, { "name" => "Alice", "age" => 30 }], parsed
    end
  end

  def test_compat_caxlsx_add_row_does_not_corrupt_cache_on_error_and_accepts_kwargs
    pkg = Oxcel::Compat::Caxlsx::Package.new(constant_memory: false)
    ws = pkg.workbook.add_worksheet(name: "S")
    ws.add_row(["ok"])
    ws.add_data_validation("A1:A5", type: :list, formula1: '"a,b"')

    assert_raises(ArgumentError) do
      ws.add_row([Oxcel::Style.new(999)], style: Oxcel::Style.new(999))
    end

    ws.merge_cells("A1:A1")
    bytes = pkg.to_stream.read
    assert_equal [["ok"]], Oxcel.open_bytes(bytes).read("S")
  end

  def test_reader_iso_dates_leap_second_gregorian_negative_serial_and_sparse_guard
    base = Oxcel.to_bytes do |wb|
      wb.add_sheet("S") { |s| s.add_row(["x"]) }
    end

    iso_xlsx = replace_zip_entry(
      base,
      "xl/worksheets/sheet1.xml",
      '<?xml version="1.0" encoding="UTF-8"?>' \
      '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">' \
      '<sheetData>' \
      '<row r="1">' \
      '<c r="A1" t="d"><v>1582-10-10</v></c>' \
      '<c r="B1" t="d"><v>2026-03-15T10:20:30z</v></c>' \
      '<c r="C1" t="d"><v>2026-03-15T19:20:30+09:00</v></c>' \
      '<c r="D1" t="d"><v>2026-03-15T23:59:60Z</v></c>' \
      '</row>' \
      '</sheetData></worksheet>'
    )

    rows = Oxcel.open_bytes(iso_xlsx).read("S")
    assert_equal Date.new(1582, 10, 10, Date::GREGORIAN), rows[0][0]
    assert_equal Time.utc(2026, 3, 15, 10, 20, 30), rows[0][1]
    assert_equal Time.utc(2026, 3, 15, 10, 20, 30), rows[0][2]
    assert_kind_of Time, rows[0][3]

    sparse_xlsx = replace_zip_entry(
      base,
      "xl/worksheets/sheet1.xml",
      '<?xml version="1.0" encoding="UTF-8"?>' \
      '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">' \
      '<dimension ref="A1:XFD1048576"/>' \
      '<sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData></worksheet>'
    )
    assert_raises(Oxcel::Error) { Oxcel.open_bytes(sparse_xlsx).read("S") }
    assert_raises(Oxcel::Error) { Oxcel.open_bytes(sparse_xlsx).formulas("S") }

    two_rows = Oxcel.to_bytes do |wb|
      wb.add_sheet("S") do |s|
        s.add_row([1])
        s.add_row([2])
      end
    end
    reader = Oxcel.open_bytes(two_rows)
    assert_raises(Oxcel::ClosedWorkbookError) do
      reader.each_row("S") do |_row|
        reader.close
      end
    end
  end

  def test_writer_hyperlink_escape_empty_save_recovery_row_bounds_and_constant_memory
    link_bytes = Oxcel.to_bytes(escape_formulas: true) do |wb|
      wb.add_sheet("Links") do |s|
        s.add_row([Oxcel.link("file:///file://=1+1")])
      end
    end
    assert_equal [["'=1+1"]], Oxcel.open_bytes(link_bytes).read("Links")

    wb = Oxcel::Workbook.new
    assert_raises(Oxcel::FileError) { wb.save("/nonexistent_dir_oxcel_test/out.xlsx") }
    wb.add_sheet("AfterErr") { |s| s.add_row(["recovered"]) }
    recovered_bytes = wb.to_bytes
    assert_includes Oxcel.open_bytes(recovered_bytes).sheet_names, "AfterErr"

    wb2 = Oxcel::Workbook.new(constant_memory: false)
    s2 = wb2.add_sheet("Bounds")
    assert_raises(ArgumentError) { s2.write_cell(1_048_576, 0, nil) }
    assert_raises(ArgumentError) { s2.write_cell(1_048_576, 0, "x") }

    cm_bytes = Oxcel.to_bytes(constant_memory: true) do |cm_wb|
      cm_wb.add_sheet("CM") do |s|
        s.row_height(1, 24)
        s.add_row(["r0"])
        s.add_row(["r1"])
      end
    end
    assert_equal [["r0"], ["r1"]], Oxcel.open_bytes(cm_bytes).read("CM")
  end

  def test_writer_align_valign_order_rich_text_error_value_and_unbound_style
    wb = Oxcel::Workbook.new(constant_memory: false, escape_formulas: true)
    assert_raises(ArgumentError) { wb.add_style(align: :top) }

    st_a = wb.add_style(valign: :vcenter, align: :general)
    st_b = wb.add_style(align: :general, valign: :vcenter)
    bold = wb.add_style(bold: true)
    bg = wb.add_style(bg_color: "#FFEECC")

    wb.add_sheet("Fmt") do |s|
      s.add_row(["a", "b"], styles: [st_a, st_b])
      s.add_row([Oxcel.cell(Oxcel.rich_text([["only", bold]]), style: bg)])
      s.add_row([Oxcel.rich_text([["\x01", nil], ["=SUM(1,2)", bold]])])
      s.add_row([Oxcel::ErrorValue.new("#DIV/0!")])
    end

    bytes = wb.to_bytes
    styles_xml = read_zip_entry(bytes, "xl/styles.xml")
    assert_includes styles_xml, 'vertical="center"'
    assert_includes styles_xml, "FFEECC"

    rows = Oxcel.open_bytes(bytes).read("Fmt")
    assert_equal "only", rows[1][0]
    assert rows[2][0].start_with?("'"), "Expected leading apostrophe at index 0, got #{rows[2][0].inspect}"
    assert_equal Oxcel::ErrorValue.new("#DIV/0!"), rows[3][0]

    wb_err = Oxcel::Workbook.new(constant_memory: false)
    wb_err.add_style(bold: true)
    unbound = Oxcel::Style.new(0)
    assert_raises(ArgumentError) do
      wb_err.add_sheet("S") { |s| s.add_row([Oxcel.cell("x", style: unbound)]) }
    end
    assert_raises(ArgumentError) do
      wb_err.add_sheet("S2") { |s| s.add_row([Oxcel.rich_text([["x", unbound]])]) }
    end
  end

  def test_template_linear_scan_external_ref_row_limit_vml_table_and_links
    tmpl_linear = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("S") do |s|
        s.add_row(["{{" * 15_000 + "{{ok}}"])
      end
    end
    t0 = Process.clock_gettime(Process::CLOCK_MONOTONIC)
    rendered_linear = Oxcel::Template.render_bytes(StringIO.new(tmpl_linear), { ok: "DONE" })
    elapsed = Process.clock_gettime(Process::CLOCK_MONOTONIC) - t0
    assert_operator elapsed, :<, 2.0
    assert_valid_xlsx(rendered_linear)
    assert_includes Oxcel.open_bytes(rendered_linear).read("S")[0][0], "DONE"

    tmpl_ext = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("Sheet1") do |s|
        s.add_row(["{{items.name}}", "{{items.val}}"])
        s.add_row([
          Oxcel.formula("=[1]Sheet1!B2+SUM(Sheet1!B1:Sheet1!B1)"),
          Oxcel.link("internal:Sheet1!B2", "Jump")
        ])
      end
    end
    rendered_ext = Oxcel::Template.render_bytes(
      StringIO.new(tmpl_ext),
      { items: [{ name: "a", val: 1 }, { name: "b", val: 2 }, { name: "c", val: 3 }] }
    )
    assert_valid_xlsx(rendered_ext)
    formulas = Oxcel.open_bytes(rendered_ext).formulas("Sheet1")
    assert_includes formulas[[3, 0]], "[1]Sheet1!B2"
    assert_includes formulas[[3, 0]], "SUM(Sheet1!B1:Sheet1!B3)"
    sheet_xml = read_zip_entry(rendered_ext, "xl/worksheets/sheet1.xml")
    assert_includes sheet_xml, 'location="Sheet1!B4"'

    tmpl_limit = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("S") do |s|
        s.write_cell(1_048_574, 0, "{{items.x}}")
      end
    end
    assert_raises(Oxcel::Error) do
      Oxcel::Template.render_bytes(
        StringIO.new(tmpl_limit),
        { items: [{ x: 1 }, { x: 2 }, { x: 3 }] }
      )
    end

    tmpl_vml = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("S") do |s|
        s.add_row(["Header"])
        s.add_row(["{{items.name}}"])
        s.add_row(["Footer"])
        s.add_note(1, 0, "Row2Note")
        s.add_note(2, 0, "Row3Note")
      end
    end
    rendered_vml = Oxcel::Template.render_bytes(StringIO.new(tmpl_vml), { items: [] })
    assert_valid_xlsx(rendered_vml)
    comments_xml = read_zip_entry(rendered_vml, "xl/comments1.xml")
    vml_xml = read_zip_entry(rendered_vml, "xl/drawings/vmlDrawing1.vml")
    refute_includes comments_xml, "Row2Note"
    assert_includes comments_xml, "Row3Note"
    assert_equal 1, vml_xml.scan(/<v:shape\b/).size

    tmpl_tbl = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("S") do |s|
        s.add_row(["{{items.name}}"])
        s.add_table(0, 0, 0, 0, header_row: false)
      end
    end
    rendered_tbl = Oxcel::Template.render_bytes(StringIO.new(tmpl_tbl), { items: [] })
    assert_valid_xlsx(rendered_tbl)
    tbl_sheet_xml = read_zip_entry(rendered_tbl, "xl/worksheets/sheet1.xml")
    refute_includes tbl_sheet_xml, "<tablePart"

    tmpl_hdr_tbl = Oxcel.to_bytes(constant_memory: false) do |wb|
      wb.add_sheet("S") do |s|
        s.add_row(["Item"])
        s.add_row(["{{items.name}}"])
        s.add_table(0, 0, 1, 0, header_row: true)
      end
    end
    rendered_hdr_tbl = Oxcel::Template.render_bytes(StringIO.new(tmpl_hdr_tbl), { items: [] })
    assert_valid_xlsx(rendered_hdr_tbl)
    hdr_tbl_sheet_xml = read_zip_entry(rendered_hdr_tbl, "xl/worksheets/sheet1.xml")
    refute_includes hdr_tbl_sheet_xml, "<tablePart"

    rendered_multi_vml = Oxcel::Template.render_bytes(
      StringIO.new(tmpl_vml),
      { items: [{ name: "a" }, { name: "b" }, { name: "c" }] }
    )
    assert_valid_xlsx(rendered_multi_vml)
    multi_comments_xml = read_zip_entry(rendered_multi_vml, "xl/comments1.xml")
    assert_includes multi_comments_xml, 'ref="A2"'
    refute_includes multi_comments_xml, 'ref="A2:A4"'
    assert_includes multi_comments_xml, 'ref="A5"'
  end

  private

  def read_zip_entry(zip_bytes, target_name)
    Tempfile.create(["zip_read", ".xlsx"]) do |tmp|
      tmp.binmode
      tmp.write(zip_bytes)
      tmp.flush
      out, _err, status = Open3.capture3("unzip", "-p", tmp.path, target_name)
      raise "Failed reading #{target_name}" unless status.success?

      out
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
