# frozen_string_literal: true

require "minitest/autorun"
require "oxcel"

class TypesTest < Minitest::Test
  ROOT = File.expand_path("..", __dir__)
  RBI_PATH = File.join(ROOT, "rbi/oxcel.rbi")
  RBS_PATH = File.join(ROOT, "sig/oxcel.rbs")

  def test_rbi_file_exists_and_is_valid_ruby_syntax
    assert File.exist?(RBI_PATH), "Expected #{RBI_PATH} to exist"
    iseq = RubyVM::InstructionSequence.compile_file(RBI_PATH)
    refute_nil iseq

    content = File.read(RBI_PATH)
    assert_includes content, "# typed: true"
    assert_includes content, "mixes_in_class_methods(::Oxcel::Resource::ClassMethods)"

    %w[
      class\ Error
      class\ FileError
      class\ ClosedWorkbookError
      class\ Reader
      class\ Workbook
      class\ Sheet
      class\ Style
      class\ Formula
      class\ Hyperlink
      class\ Cell
      module\ Resource
      module\ Diff
      class\ DiffResult
      class\ CellDiff
      module\ Rails
      module\ Roo
      module\ Caxlsx
    ].each do |decl|
      assert_includes content, decl, "Missing #{decl} in rbi/oxcel.rbi"
    end
  end

  def test_rbs_file_exists_and_parses_cleanly
    assert File.exist?(RBS_PATH), "Expected #{RBS_PATH} to exist"
    content = File.read(RBS_PATH)

    %w[
      class\ Error
      class\ Reader
      class\ Workbook
      class\ Sheet
      module\ Resource
      module\ Diff
      class\ DiffResult
      class\ CellDiff
      module\ Rails
      module\ Roo
      module\ Caxlsx
    ].each do |decl|
      assert_includes content, decl, "Missing #{decl} in sig/oxcel.rbs"
    end

    begin
      require "rbs"
    rescue LoadError
      return
    end

    _buffer, _directives, decls = RBS::Parser.parse_signature(content)
    refute_empty decls
  end
end
