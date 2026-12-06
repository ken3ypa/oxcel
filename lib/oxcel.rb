# frozen_string_literal: true

require "date"
require_relative "oxcel/version"

begin
  RUBY_VERSION =~ /(\d+\.\d+)/
  require_relative "oxcel/#{Regexp.last_match(1)}/oxcel"
rescue LoadError
  require_relative "oxcel/oxcel"
end

require_relative "oxcel/configuration"
require_relative "oxcel/a1"
require_relative "oxcel/types"
require_relative "oxcel/reader"
require_relative "oxcel/sheet"
require_relative "oxcel/workbook"
require_relative "oxcel/resource"
require_relative "oxcel/schema"
require_relative "oxcel/template"

module Oxcel
  private_constant :NativeReader, :NativeWriter, :NativeTemplate

  autoload :Diff, File.expand_path("oxcel/diff", __dir__)
  autoload :CellDiff, File.expand_path("oxcel/diff", __dir__)
  autoload :DiffResult, File.expand_path("oxcel/diff", __dir__)

  module Compat
    autoload :Roo, File.expand_path("oxcel/compat/roo", __dir__)
    autoload :Caxlsx, File.expand_path("oxcel/compat/caxlsx", __dir__)
  end

  class << self
    def config
      @config ||= Configuration.new
    end
    alias configuration config

    def configure
      yield config if block_given?
      config
    end

    def reset_config!
      @config = Configuration.new
    end
    alias reset_configuration! reset_config!

    def open(path_or_io, format: nil, password: nil)
      reader = Reader.new(path_or_io, format: format, password: password)
      return reader unless block_given?

      begin
        yield reader
      ensure
        reader.close
      end
    end

    def open_bytes(bytes, format: nil, password: nil)
      reader = Reader.from_bytes(bytes, format: format, password: password)
      return reader unless block_given?

      begin
        yield reader
      ensure
        reader.close
      end
    end

    def sheet_names(path_or_io, format: nil, password: nil)
      open(path_or_io, format: format, password: password, &:sheet_names)
    end

    def read(path_or_io, sheet: nil, format: nil, password: nil, coerce_integers: nil, expand_merged: false)
      open(path_or_io, format: format, password: password) do |reader|
        reader.read(sheet, coerce_integers: coerce_integers, expand_merged: expand_merged)
      end
    end

    def each_row(path_or_io, sheet: nil, format: nil, password: nil, coerce_integers: nil, skip_empty: false, expand_merged: false, preserve_leading_empty: false, &block)
      if block_given?
        open(path_or_io, format: format, password: password) do |reader|
          reader.each_row(
            sheet,
            coerce_integers: coerce_integers,
            skip_empty: skip_empty,
            expand_merged: expand_merged,
            preserve_leading_empty: preserve_leading_empty,
            &block
          )
        end
      else
        Enumerator.new do |yielder|
          open(path_or_io, format: format, password: password) do |reader|
            reader.each_row(
              sheet,
              coerce_integers: coerce_integers,
              skip_empty: skip_empty,
              expand_merged: expand_merged,
              preserve_leading_empty: preserve_leading_empty
            ) { |row| yielder << row }
          end
        end
      end
    end

    def each_hash(path_or_io, sheet: nil, format: nil, password: nil, headers: nil, coerce_integers: nil, symbolize_keys: false, skip_empty: true, expand_merged: false, &block)
      if block_given?
        open(path_or_io, format: format, password: password) do |reader|
          reader.each_hash(
            sheet,
            headers: headers,
            coerce_integers: coerce_integers,
            symbolize_keys: symbolize_keys,
            skip_empty: skip_empty,
            expand_merged: expand_merged,
            &block
          )
        end
      else
        Enumerator.new do |yielder|
          open(path_or_io, format: format, password: password) do |reader|
            reader.each_hash(
              sheet,
              headers: headers,
              coerce_integers: coerce_integers,
              symbolize_keys: symbolize_keys,
              skip_empty: skip_empty,
              expand_merged: expand_merged
            ) { |row| yielder << row }
          end
        end
      end
    end

    def write(path, constant_memory: nil, escape_formulas: nil)
      workbook = Workbook.new(constant_memory: constant_memory, escape_formulas: escape_formulas)
      yield workbook if block_given?
      workbook.save(path)
      path
    end

    def to_bytes(constant_memory: nil, escape_formulas: nil)
      workbook = Workbook.new(constant_memory: constant_memory, escape_formulas: escape_formulas)
      yield workbook if block_given?
      workbook.to_bytes
    end

    def formula(expression)
      Formula.new(expression)
    end

    def link(url, text = nil)
      Hyperlink.new(url, text)
    end

    def cell(value, style: nil)
      Cell.new(value, style: style)
    end

    def rich_text(segments)
      RichText.new(segments)
    end

    def diff(
      left,
      right,
      sheets: nil,
      format_left: nil,
      format_right: nil,
      tolerance: 0.0,
      ignore_trailing_nils: true,
      coerce_integers: true,
      max_diffs: 100,
      check_formulas: false,
      check_merged: false
    )
      Diff.compare(
        left,
        right,
        sheets: sheets,
        format_left: format_left,
        format_right: format_right,
        tolerance: tolerance,
        ignore_trailing_nils: ignore_trailing_nils,
        coerce_integers: coerce_integers,
        max_diffs: max_diffs,
        check_formulas: check_formulas,
        check_merged: check_merged
      )
    end
  end
end

# Rails integration:
# Automatically registers the Railtie when Rails is present; zero overhead outside Rails.
require_relative "oxcel/rails" if defined?(::Rails::Railtie)
