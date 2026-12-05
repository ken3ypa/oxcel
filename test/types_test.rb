# frozen_string_literal: true

require "minitest/autorun"
require "oxcel"
require "oxcel/rails"
require "oxcel/diff"
require "oxcel/compat/roo"
require "oxcel/compat/caxlsx"

class TypesTest < Minitest::Test
  ROOT = File.expand_path("..", __dir__)
  RBI_PATH = File.join(ROOT, "rbi/oxcel.rbi")
  RBS_PATH = File.join(ROOT, "sig/oxcel.rbs")

  PUBLIC_TARGETS = [
    Oxcel,
    Oxcel::Configuration,
    Oxcel::A1,
    Oxcel::Formula,
    Oxcel::Hyperlink,
    Oxcel::Cell,
    Oxcel::Style,
    Oxcel::Reader,
    Oxcel::Sheet,
    Oxcel::Workbook,
    Oxcel::Resource,
    Oxcel::Resource::Config,
    Oxcel::Resource::ClassMethods,
    Oxcel::CellDiff,
    Oxcel::DiffResult,
    Oxcel::Diff,
    Oxcel::Rails,
    Oxcel::Compat::Roo::Cell,
    Oxcel::Compat::Roo::Sheet,
    Oxcel::Compat::Roo::Excelx,
    Oxcel::Compat::Roo::Spreadsheet,
    Oxcel::Compat::Caxlsx::A1Ref,
    Oxcel::Compat::Caxlsx::Styles,
    Oxcel::Compat::Caxlsx::Pane,
    Oxcel::Compat::Caxlsx::SheetView,
    Oxcel::Compat::Caxlsx::Worksheet,
    Oxcel::Compat::Caxlsx::Workbook,
    Oxcel::Compat::Caxlsx::Package
  ].freeze

  IGNORED_HOOK_METHODS = %i[included inherited].freeze

  def test_rbi_file_exists_and_is_valid_ruby_syntax
    assert File.exist?(RBI_PATH), "Expected #{RBI_PATH} to exist"
    iseq = RubyVM::InstructionSequence.compile_file(RBI_PATH)
    refute_nil iseq

    content = File.read(RBI_PATH)
    assert_includes content, "# typed: true"
    assert_includes content, "mixes_in_class_methods(::Oxcel::Resource::ClassMethods)"
  end

  def test_all_public_methods_are_declared_in_rbi_and_rbs
    rbi = File.read(RBI_PATH)
    rbs = File.read(RBS_PATH)

    missing_rbi = []
    missing_rbs = []

    PUBLIC_TARGETS.each do |mod|
      instance_methods = mod.public_instance_methods(false) - IGNORED_HOOK_METHODS
      singleton_methods = mod.singleton_methods(false) - IGNORED_HOOK_METHODS

      instance_methods.each do |m|
        missing_rbi << "#{mod}##{m}" unless rbi_declares_method?(rbi, m)
        missing_rbs << "#{mod}##{m}" unless rbs_declares_method?(rbs, m)
      end

      singleton_methods.each do |m|
        missing_rbi << "#{mod}.#{m}" unless rbi_declares_method?(rbi, m)
        missing_rbs << "#{mod}.#{m}" unless rbs_declares_method?(rbs, m)
      end
    end

    assert_empty missing_rbi, "Methods missing from rbi/oxcel.rbi:\n  #{missing_rbi.join("\n  ")}"
    assert_empty missing_rbs, "Methods missing from sig/oxcel.rbs:\n  #{missing_rbs.join("\n  ")}"
  end

  def test_rbs_file_parses_cleanly
    assert File.exist?(RBS_PATH), "Expected #{RBS_PATH} to exist"
    content = File.read(RBS_PATH)

    begin
      require "rbs"
    rescue LoadError
      return
    end

    _buffer, _directives, decls = RBS::Parser.parse_signature(content)
    refute_empty decls
  end

  private

  def rbi_declares_method?(content, name)
    escaped = Regexp.escape(name.to_s)
    content.match?(/^\s*def\s+(?:self\.)?#{escaped}(?:[\s(;]|$)/)
  end

  def rbs_declares_method?(content, name)
    str = name.to_s
    escaped = Regexp.escape(str)
    return true if content.match?(/^\s*def\s+(?:self\.)?#{escaped}\s*:/)
    return true if content.match?(/^\s*alias\s+(?:self\.)?#{escaped}\s+/)

    base = str.end_with?("=") ? Regexp.escape(str.chop) : escaped
    if str.end_with?("=")
      content.match?(/^\s*attr_(?:accessor|writer)\s+#{base}\s*:/)
    else
      content.match?(/^\s*attr_(?:reader|accessor)\s+#{base}\s*:/)
    end
  end
end
