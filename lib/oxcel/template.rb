# frozen_string_literal: true

module Oxcel
  # High-speed Rust-backed `.xlsx` template fill engine.
  # Preserves styles, borders, embedded logos, print settings, and merged cells
  # while replacing `{{scalar}}` / `{{nested.key}}` placeholders and expanding
  # repeating table rows (`{{items.name}}`, `{{items.amount}}`) with automatic
  # row/merge-range shifting.
  module Template
    module_function

    def render_bytes(template, data = {}, escape_formulas: nil)
      bytes = read_template_bytes(template)
      scalars, tables = partition_data(data)
      escape = escape_formulas.nil? ? !!Oxcel.config.escape_formulas : !!escape_formulas
      NativeTemplate.render_bytes(bytes, scalars, tables, escape)
    end

    def render(template, output_path, data = {}, escape_formulas: nil)
      bytes = render_bytes(template, data, escape_formulas: escape_formulas)
      File.binwrite(output_path.to_s, bytes)
      output_path
    end

    def read_template_bytes(template)
      if template.respond_to?(:to_path) && !template.is_a?(String)
        path = template.to_path&.to_s
        if path && !path.empty? && (!template.respond_to?(:read) || File.exist?(path))
          File.binread(path)
        elsif template.respond_to?(:read)
          template.read.b
        else
          File.binread(path.to_s)
        end
      elsif template.respond_to?(:read)
        template.read.b
      elsif template.is_a?(String) && template.encoding == Encoding::BINARY && template.start_with?("PK\x03\x04".b)
        template
      else
        File.binread(template.to_s)
      end
    rescue SystemCallError => error
      raise FileError, "Failed to read template #{template.inspect}: #{error.message}"
    end
    private_class_method :read_template_bytes

    def partition_data(data)
      scalars = {}
      tables = {}
      flatten_hash(data || {}, nil, scalars, tables)
      [scalars, tables]
    end
    private_class_method :partition_data

    def flatten_hash(hash, prefix, scalars, tables)
      hash.each do |raw_key, value|
        key = prefix ? "#{prefix}.#{raw_key}" : raw_key.to_s
        case value
        when Hash
          flatten_hash(value, key, scalars, tables)
        when Array
          if value.empty?
            tables[key] = []
            scalars[key] = ""
          elsif value.all? { |item| item.is_a?(Hash) }
            tables[key] = value.map { |row| flatten_row_hash(row) }
          else
            scalars[key] = value.join(", ")
          end
        else
          scalars[key] = normalize_scalar(value)
        end
      end
    end
    private_class_method :flatten_hash

    def flatten_row_hash(hash, prefix = nil, out = {})
      hash.each do |raw_key, value|
        key = prefix ? "#{prefix}.#{raw_key}" : raw_key.to_s
        case value
        when Hash
          flatten_row_hash(value, key, out)
        when Array
          out[key] = value.map { |item| normalize_scalar(item) }.join(", ")
        else
          out[key] = normalize_scalar(value)
        end
      end
      out
    end
    private_class_method :flatten_row_hash

    def normalize_scalar(value)
      if defined?(DateTime) && value.is_a?(DateTime)
        value.strftime("%Y-%m-%d %H:%M:%S")
      elsif value.is_a?(Time)
        value.strftime("%Y-%m-%d %H:%M:%S")
      elsif value.is_a?(Date)
        value.strftime("%Y-%m-%d")
      else
        value
      end
    end
    private_class_method :normalize_scalar
  end
end
