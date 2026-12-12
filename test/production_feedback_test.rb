# frozen_string_literal: true

require "minitest/autorun"
require "prism"
require "stringio"
require "zip"
require "oxcel"
require "oxcel/diff"
require "oxcel/testing"
require "oxcel/compat/roo"
require "oxcel/compat/caxlsx"

class ProductionFeedbackTest < Minitest::Test
  def setup
    Oxcel.reset_config!
  end

  def teardown
    Oxcel.reset_config!
  end

  def test_rbi_type_aliases_are_fully_qualified
    rbi_path = File.expand_path("../rbi/oxcel.rbi", __dir__)
    aliases = %w[CellValue SheetSelector FormatOption StyleOption PathLike]
    unqualified = []

    File.readlines(rbi_path).each_with_index do |line, idx|
      lineno = idx + 1
      next if lineno <= 20 && line.include?("T.type_alias")

      line.scan(/(?<!::)\b(#{aliases.join("|")})\b/) do |match|
        unqualified << "rbi/oxcel.rbi:#{lineno}: #{match[0]}"
      end
    end

    assert_empty unqualified, "Unqualified type aliases found in rbi/oxcel.rbi:\n#{unqualified.join("\n")}"
  end

  def test_rbi_block_parameters_match_ruby_methods
    rbi_path = File.expand_path("../rbi/oxcel.rbi", __dir__)
    result = Prism.parse_file(rbi_path)
    assert_empty result.errors, "rbi/oxcel.rbi has syntax errors"

    mismatches = []
    walk = lambda do |node, ns, sclass|
      case node
      when Prism::ModuleNode, Prism::ClassNode
        walk.call(node.body, ns + [node.constant_path.slice], false) if node.body
      when Prism::SingletonClassNode
        walk.call(node.body, ns, true) if node.body
      when Prism::DefNode
        if !node.parameters&.block.nil?
          is_class = sclass || !node.receiver.nil?
          mod_path = ns.join("::")
          name = node.name.to_s
          target = Object.const_get(mod_path)
          method_obj = is_class ? target.method(name) : target.instance_method(name)
          unless method_obj.parameters.any? { |kind, _| kind == :block }
            mismatches << "#{mod_path}#{is_class ? "." : "#"}#{name} (rbi:#{node.location.start_line})"
          end
        end
      else
        node.compact_child_nodes.each { |child| walk.call(child, ns, sclass) } if node.respond_to?(:compact_child_nodes)
      end
    end

    walk.call(result.value, [], false)
    assert_empty mismatches, "RBI methods declaring &block without explicit &block in Ruby:\n#{mismatches.join("\n")}"
  end

  def test_max_uncompressed_size_per_call_and_config
    bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Data") do |s|
        200.times { |i| s.add_row([i, "payload-#{i}-#{'x' * 40}"]) }
      end
    end

    err = assert_raises(Oxcel::FileError) do
      Oxcel.open_bytes(bytes, max_uncompressed_size: 1024) { |r| r.read }
    end
    assert_includes err.message, "max_uncompressed_size:"

    rows = Oxcel.open_bytes(bytes, max_uncompressed_size: 10 * 1024 * 1024) { |r| r.read }
    assert_equal 200, rows.size

    Oxcel.configure { |c| c.max_uncompressed_size = 1024 }
    assert_raises(Oxcel::FileError) { Oxcel.open_bytes(bytes) { |r| r.read } }
    rows_override = Oxcel.open_bytes(bytes, max_uncompressed_size: 10 * 1024 * 1024) { |r| r.read }
    assert_equal 200, rows_override.size

    diff_res = Oxcel.diff(StringIO.new(bytes), StringIO.new(bytes), max_uncompressed_size: 10 * 1024 * 1024)
    assert_predicate diff_res, :identical?

    schema = Class.new do
      include Oxcel::Schema
      column :id, header: "0", type: :integer
    end
    schema_res = schema.import_bytes(bytes, max_uncompressed_size: 10 * 1024 * 1024)
    assert_equal 199, schema_res.total_rows

    assert_raises(ArgumentError) { Oxcel.config.max_uncompressed_size = 0 }
    assert_raises(ArgumentError) { Oxcel.config.max_uncompressed_size = -10 }
    assert_raises(ArgumentError) { Oxcel.config.max_uncompressed_size = "100" }
  end

  def test_pure_time_and_elapsed_duration_roundtrip_and_csv
    t_midnight = Oxcel::TimeOfDay.new(0, 0, 0)
    t_morning = Oxcel::TimeOfDay.new(9, 30, 15)
    d_over24 = Oxcel::Duration.new(hours: 26, min: 0, sec: 0)
    d_long = Oxcel::Duration.new(hours: 32, min: 15, sec: 45)

    bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Attendance") do |s|
        s.add_row(%w[Label Value])
        s.add_row(["Midnight", t_midnight])
        s.add_row(["Start", t_morning])
        s.add_row(["Overtime", d_over24])
        s.add_row(["Monthly", d_long])
        s.add_row(["Date", Date.new(2026, 4, 1)])
      end
    end

    rows = Oxcel.open_bytes(bytes) { |r| r.read }
    assert_equal t_midnight, rows[1][1]
    assert_instance_of Oxcel::TimeOfDay, rows[1][1]
    assert_equal "00:00:00", rows[1][1].to_s

    assert_equal t_morning, rows[2][1]
    assert_equal "09:30:15", rows[2][1].to_s
    assert_equal "09:30", rows[2][1].strftime("%H:%M")

    assert_equal d_over24, rows[3][1]
    assert_instance_of Oxcel::Duration, rows[3][1]
    assert_equal 26, rows[3][1].hours
    assert_equal 0, rows[3][1].min
    assert_equal "26:00:00", rows[3][1].to_s

    assert_equal d_long, rows[4][1]
    assert_equal 32, rows[4][1].hours
    assert_equal 15, rows[4][1].min
    assert_equal 45, rows[4][1].sec
    assert_equal "32:15:45", rows[4][1].to_s

    assert_equal Date.new(2026, 4, 1), rows[5][1]

    csv = Oxcel.open_bytes(bytes) { |r| r.to_csv }
    refute_includes csv, "1899-12-31"
    assert_includes csv, "Midnight,00:00:00\n"
    assert_includes csv, "Start,09:30:15\n"
    assert_includes csv, "Overtime,26:00:00\n"
    assert_includes csv, "Monthly,32:15:45\n"
    assert_includes csv, "Date,2026-04-01\n"
  end

  def test_reader_to_csv_and_pad_to_and_roo_to_csv
    bytes = Oxcel.to_bytes do |wb|
      wb.add_sheet("Sheet1") do |s|
        s.add_row(%w[A B C D])
        s.add_row([1, "hello"])
        s.add_row([2, "world", 3, 4, 5])
      end
    end

    padded = []
    Oxcel.open_bytes(bytes) do |r|
      r.each_row(coerce_integers: true, pad_to: 4) { |row| padded << row }
    end
    assert_equal [%w[A B C D], [1, "hello", nil, nil], [2, "world", 3, 4, 5]], padded

    enum_padded = Oxcel.each_row(StringIO.new(bytes), coerce_integers: true, pad_to: 4).to_a
    assert_equal padded, enum_padded

    assert_raises(ArgumentError) do
      Oxcel.open_bytes(bytes) { |r| r.each_row(pad_to: -1).to_a }
    end

    io = StringIO.new
    ret = Oxcel.open_bytes(bytes) { |r| r.to_csv(io: io, pad_to: 4, separator: "\t") }
    assert_same io, ret
    assert_equal "A\tB\tC\tD\n1\thello\t\t\n2\tworld\t3\t4\t5\n", io.string

    roo_csv = Oxcel::Compat::Roo::Spreadsheet.open(StringIO.new(bytes)) { |book| book.to_csv }
    assert_equal "A,B,C,D\n1,hello\n2,world,3,4,5\n", roo_csv
  end

  def test_schema_text_format_sets_column_level_style_in_template
    schema_cls = Class.new do
      include Oxcel::Schema

      sheet_name "Employees"
      column :code, header: "社員番号", type: :string, required: true, text_format: true, width: 14
      column :name, header: "氏名", type: :string, required: true
    end

    assert_raises(ArgumentError) do
      Class.new do
        include Oxcel::Schema
        column :bad, type: :string, text_format: true, num_format: "#,##0"
      end
    end

    bytes = schema_cls.template_bytes
    sheet_xml = nil
    styles_xml = nil
    Zip::File.open_buffer(bytes) do |zip|
      sheet_xml = zip.read("xl/worksheets/sheet1.xml")
      styles_xml = zip.read("xl/styles.xml")
    end

    assert_match(/<col\b[^>]*\bmin="1"[^>]*\bmax="1"[^>]*\bstyle="\d+"/, sheet_xml)
    assert_includes styles_xml, 'formatCode="@"'
  end
end
