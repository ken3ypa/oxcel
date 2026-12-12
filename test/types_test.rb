# frozen_string_literal: true

require "minitest/autorun"
require "ripper"
require "oxcel"
require "oxcel/cli"
require "oxcel/rails"
require "oxcel/diff"
require "oxcel/testing"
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
    Oxcel::ErrorValue,
    Oxcel::RichText,
    Oxcel::TimeOfDay,
    Oxcel::Duration,
    Oxcel::Reader,
    Oxcel::Sheet,
    Oxcel::Workbook,
    Oxcel::Exporter,
    Oxcel::Exporter::Config,
    Oxcel::Exporter::ClassMethods,
    Oxcel::Schema,
    Oxcel::Schema::Issue,
    Oxcel::Schema::Result,
    Oxcel::Schema::Config,
    Oxcel::Schema::ClassMethods,
    Oxcel::Template,
    Oxcel::CLI,
    Oxcel::Testing::Helpers,
    Oxcel::Testing::MinitestAssertions,
    Oxcel::Testing::SheetMatcher,
    Oxcel::Testing::RSpecMatchers,
    Oxcel::Diff,
    Oxcel::Diff::CellDiff,
    Oxcel::Diff::Result,
    Oxcel::Rails,
    Oxcel::Compat::Roo::Cell,
    Oxcel::Compat::Roo::Sheet,
    Oxcel::Compat::Roo::Excelx,
    Oxcel::Compat::Roo::Spreadsheet,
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
    assert_includes content, "mixes_in_class_methods(::Oxcel::Exporter::ClassMethods)"
  end

  def test_rbi_matches_all_public_methods_and_keyword_args_per_scope
    rbi_index = extract_rbi_methods(File.read(RBI_PATH))

    missing = []
    kwarg_mismatches = []

    PUBLIC_TARGETS.each do |mod|
      scope = mod.name
      declared_instance = rbi_index[:instance][scope] || {}
      declared_singleton = rbi_index[:singleton][scope] || {}

      (mod.public_instance_methods(false) - IGNORED_HOOK_METHODS).each do |name|
        unless declared_instance.key?(name)
          missing << "#{scope}##{name}"
          next
        end
        actual_kw = keyword_names(mod.instance_method(name))
        declared_kw = declared_instance[name]
        unless actual_kw == declared_kw
          kwarg_mismatches << "#{scope}##{name} (actual=#{actual_kw.inspect}, rbi=#{declared_kw.inspect})"
        end
      end

      (mod.singleton_methods(false) - IGNORED_HOOK_METHODS).each do |name|
        unless declared_singleton.key?(name)
          missing << "#{scope}.#{name}"
          next
        end
        actual_kw = keyword_names(mod.method(name))
        declared_kw = declared_singleton[name]
        unless actual_kw == declared_kw
          kwarg_mismatches << "#{scope}.#{name} (actual=#{actual_kw.inspect}, rbi=#{declared_kw.inspect})"
        end
      end
    end

    assert_empty missing, "Methods missing from rbi/oxcel.rbi:\n  #{missing.join("\n  ")}"
    assert_empty kwarg_mismatches, "Keyword argument drift in rbi/oxcel.rbi:\n  #{kwarg_mismatches.join("\n  ")}"
  end

  def test_policy_kwargs_never_drift_across_write_and_read_apis
    write_policy_keys = %i[escape_formulas large_integers on_truncate strict]
    write_targets = {
      "Oxcel.write" => Oxcel.method(:write),
      "Oxcel.to_bytes" => Oxcel.method(:to_bytes),
      "Oxcel::Workbook#initialize" => Oxcel::Workbook.instance_method(:initialize),
      "Oxcel::Exporter#initialize" => Oxcel::Exporter.instance_method(:initialize),
      "Oxcel::Template.render_bytes" => Oxcel::Template.method(:render_bytes),
      "Oxcel::Template.render" => Oxcel::Template.method(:render)
    }
    write_targets.each do |label, meth|
      actual = keyword_names(meth)
      missing_keys = write_policy_keys - actual
      assert_empty missing_keys, "#{label} is missing write policy kwargs: #{missing_keys.inspect}"
    end

    scoped_kw = keyword_names(Oxcel::Workbook.instance_method(:with_write_policies))
    assert_empty(%i[escape_formulas large_integers on_truncate] - scoped_kw)

    read_targets = {
      "Oxcel.open" => Oxcel.method(:open),
      "Oxcel.open_bytes" => Oxcel.method(:open_bytes),
      "Oxcel.read" => Oxcel.method(:read),
      "Oxcel.each_row" => Oxcel.method(:each_row),
      "Oxcel.each_hash" => Oxcel.method(:each_hash),
      "Oxcel::Reader#initialize" => Oxcel::Reader.instance_method(:initialize),
      "Oxcel::Reader.from_bytes" => Oxcel::Reader.method(:from_bytes),
      "Oxcel::Schema::ClassMethods#import" => Oxcel::Schema::ClassMethods.instance_method(:import),
      "Oxcel::Schema::ClassMethods#import_bytes" => Oxcel::Schema::ClassMethods.instance_method(:import_bytes),
      "Oxcel::Schema::ClassMethods#each_valid_row" => Oxcel::Schema::ClassMethods.instance_method(:each_valid_row),
      "Oxcel::Schema::ClassMethods#each_valid_row_bytes" => Oxcel::Schema::ClassMethods.instance_method(:each_valid_row_bytes)
    }
    read_targets.each do |label, meth|
      actual = keyword_names(meth)
      assert_includes actual, :max_uncompressed_size, "#{label} is missing :max_uncompressed_size"
    end

    dup_header_targets = {
      "Oxcel.each_hash" => Oxcel.method(:each_hash),
      "Oxcel::Reader#each_hash" => Oxcel::Reader.instance_method(:each_hash),
      "Oxcel::Schema::ClassMethods#import" => Oxcel::Schema::ClassMethods.instance_method(:import),
      "Oxcel::Schema::ClassMethods#import_bytes" => Oxcel::Schema::ClassMethods.instance_method(:import_bytes),
      "Oxcel::Schema::ClassMethods#each_valid_row" => Oxcel::Schema::ClassMethods.instance_method(:each_valid_row),
      "Oxcel::Schema::ClassMethods#each_valid_row_bytes" => Oxcel::Schema::ClassMethods.instance_method(:each_valid_row_bytes)
    }
    dup_header_targets.each do |label, meth|
      actual = keyword_names(meth)
      missing_keys = %i[duplicate_headers strict] - actual
      assert_empty missing_keys, "#{label} is missing duplicate-header/strict kwargs: #{missing_keys.inspect}"
    end
  end

  def test_rbs_matches_all_public_methods_per_scope
    assert File.exist?(RBS_PATH), "Expected #{RBS_PATH} to exist"
    content = File.read(RBS_PATH)

    begin
      require "rbs"
    rescue LoadError
      return
    end

    _buffer, _directives, decls = RBS::Parser.parse_signature(content)
    refute_empty decls

    rbs_index = extract_rbs_methods(decls)
    missing = []

    PUBLIC_TARGETS.each do |mod|
      scope = mod.name
      declared_instance = rbs_index[:instance][scope] || []
      declared_singleton = rbs_index[:singleton][scope] || []

      (mod.public_instance_methods(false) - IGNORED_HOOK_METHODS).each do |name|
        missing << "#{scope}##{name}" unless declared_instance.include?(name)
      end

      (mod.singleton_methods(false) - IGNORED_HOOK_METHODS).each do |name|
        missing << "#{scope}.#{name}" unless declared_singleton.include?(name)
      end
    end

    assert_empty missing, "Methods missing from sig/oxcel.rbs:\n  #{missing.join("\n  ")}"
  end

  private

  def keyword_names(method_obj)
    method_obj.parameters.select { |type, _| type == :key || type == :keyreq }.map(&:last).sort
  end

  def extract_rbi_methods(source)
    sexp = Ripper.sexp(source)
    index = { instance: Hash.new { |h, k| h[k] = {} }, singleton: Hash.new { |h, k| h[k] = {} } }
    walk_rbi_sexp(sexp, [], false, index)
    index
  end

  def walk_rbi_sexp(node, namespace, in_sclass, index)
    return unless node.is_a?(Array)

    case node[0]
    when :module
      name = extract_const_name(node[1])
      walk_rbi_sexp(node[2], namespace + [name], false, index)
    when :class
      name = extract_const_name(node[1])
      walk_rbi_sexp(node[3], namespace + [name], false, index)
    when :sclass
      walk_rbi_sexp(node[2], namespace, true, index)
    when :def
      method_name = node[1][1].to_sym
      kwargs = extract_rbi_kwargs(node[2])
      scope = namespace.join("::")
      bucket = in_sclass ? index[:singleton] : index[:instance]
      bucket[scope][method_name] = kwargs
    when :defs
      method_name = node[3][1].to_sym
      kwargs = extract_rbi_kwargs(node[4])
      scope = namespace.join("::")
      index[:singleton][scope][method_name] = kwargs
    else
      node.each { |child| walk_rbi_sexp(child, namespace, in_sclass, index) if child.is_a?(Array) }
    end
  end

  def extract_const_name(const_node)
    return const_node[1][1] if const_node[0] == :const_ref
    return const_node[2][1] if const_node[0] == :const_path_ref

    const_node.to_s
  end

  def extract_rbi_kwargs(params_node)
    params = params_node[0] == :paren ? params_node[1] : params_node
    return [] unless params.is_a?(Array) && params[0] == :params

    # Ripper :params layout: [req, opt, rest, post, kwargs, kwrest, block]
    kw_list = params[5]
    return [] unless kw_list.is_a?(Array)

    kw_list.filter_map do |entry|
      label = entry[0]
      next unless label.is_a?(Array) && label[0] == :@label

      label[1].chomp(":").to_sym
    end.sort
  end

  def extract_rbs_methods(decls)
    index = { instance: Hash.new { |h, k| h[k] = [] }, singleton: Hash.new { |h, k| h[k] = [] } }
    walk_rbs_decls(decls, [], index)
    index
  end

  def walk_rbs_decls(decls, namespace, index)
    decls.each do |decl|
      next unless decl.is_a?(RBS::AST::Declarations::Class) || decl.is_a?(RBS::AST::Declarations::Module)

      scope_parts = namespace + [decl.name.name.to_s]
      scope = scope_parts.join("::")

      decl.members.each do |member|
        case member
        when RBS::AST::Declarations::Class, RBS::AST::Declarations::Module
          walk_rbs_decls([member], scope_parts, index)
        when RBS::AST::Members::MethodDefinition
          index[:instance][scope] << member.name if member.instance?
          index[:singleton][scope] << member.name if member.singleton?
        when RBS::AST::Members::Alias
          index[:instance][scope] << member.new_name if member.instance?
          index[:singleton][scope] << member.new_name if member.singleton?
        when RBS::AST::Members::AttrReader
          bucket = member.kind == :singleton ? index[:singleton] : index[:instance]
          bucket[scope] << member.name
        when RBS::AST::Members::AttrWriter
          bucket = member.kind == :singleton ? index[:singleton] : index[:instance]
          bucket[scope] << :"#{member.name}="
        when RBS::AST::Members::AttrAccessor
          bucket = member.kind == :singleton ? index[:singleton] : index[:instance]
          bucket[scope] << member.name
          bucket[scope] << :"#{member.name}="
        end
      end
    end
  end
end
