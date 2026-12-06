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
      target = output_path.respond_to?(:to_path) ? output_path.to_path.to_s : output_path.to_s
      begin
        File.binwrite(target, bytes)
      rescue SystemCallError => error
        raise FileError, "Failed to write rendered template to #{target.inspect}: #{error.message}"
      end
      output_path
    end

    def read_template_bytes(template)
      raise TypeError, "Oxcel::Reader cannot be passed as a template" if template.is_a?(Reader)
      raise IOError, "closed stream" if template.respond_to?(:closed?) && template.closed?

      if template.respond_to?(:to_path) && !template.is_a?(String)
        path = template.to_path&.to_s
        if path && !path.empty? && (!template.respond_to?(:read) || File.exist?(path))
          template.flush if template.respond_to?(:flush)
          File.binread(path)
        elsif template.respond_to?(:read)
          data = template.read
          raise FileError, "Template IO returned nil" unless data.is_a?(String)

          data.b
        else
          File.binread(path.to_s)
        end
      elsif template.respond_to?(:read)
        data = template.read
        raise FileError, "Template IO returned nil" unless data.is_a?(String)

        data.b
      elsif template.is_a?(String) && template.b.start_with?("PK\x03\x04".b)
        template.b
      elsif template.is_a?(String) && template.b.include?("\x00".b)
        raise FileError, "Invalid xlsx template bytes"
      else
        File.binread(template.to_s)
      end
    rescue SystemCallError => error
      label = template.inspect
      label = "#{label[0, 117]}..." if label.length > 120
      raise FileError, "Failed to read template #{label}: #{error.message}"
    end
    private_class_method :read_template_bytes

    def partition_data(data)
      raise TypeError, "template data must be a Hash or nil" unless data.nil? || data.is_a?(Hash)

      scalars = {}
      tables = {}
      flatten_hash(data || {}, nil, scalars, tables, {})
      [scalars, tables]
    end
    private_class_method :partition_data

    def flatten_hash(hash, prefix, scalars, tables, seen)
      raise ArgumentError, "cyclic Hash detected in template data" if seen[hash.object_id]

      seen[hash.object_id] = true
      hash.each do |raw_key, value|
        key = prefix ? "#{prefix}.#{raw_key}" : raw_key.to_s
        case value
        when Hash
          flatten_hash(value, key, scalars, tables, seen)
        when Array
          if value.empty?
            tables[key] = []
            scalars[key] = ""
          elsif value.all? { |item| item.is_a?(Hash) }
            tables[key] = value.map { |row| flatten_row_hash(row, nil, {}, seen) }
          elsif value.any? { |item| item.is_a?(Hash) }
            raise TypeError, "template table #{key.inspect} cannot mix Hash and non-Hash elements"
          else
            scalars[key] = normalize_array_scalar(value, seen)
          end
        else
          scalars[key] = normalize_scalar(value)
        end
      end
    ensure
      seen.delete(hash.object_id)
    end
    private_class_method :flatten_hash

    def flatten_row_hash(hash, prefix = nil, out = {}, seen = {})
      raise ArgumentError, "cyclic Hash detected in template data" if seen[hash.object_id]

      seen[hash.object_id] = true
      hash.each do |raw_key, value|
        key = prefix ? "#{prefix}.#{raw_key}" : raw_key.to_s
        case value
        when Hash
          flatten_row_hash(value, key, out, seen)
        when Array
          out[key] = normalize_array_scalar(value, seen)
        else
          out[key] = normalize_scalar(value)
        end
      end
      out
    ensure
      seen.delete(hash.object_id)
    end
    private_class_method :flatten_row_hash

    def normalize_array_scalar(arr, seen)
      raise ArgumentError, "cyclic Array detected in template data" if seen[arr.object_id]

      seen[arr.object_id] = true
      arr.map do |item|
        item.is_a?(Array) ? normalize_array_scalar(item, seen) : normalize_scalar(item)
      end.join(", ")
    ensure
      seen.delete(arr.object_id)
    end
    private_class_method :normalize_array_scalar

    def normalize_scalar(value)
      depth = 0
      while value.is_a?(Cell) && depth < 16
        value = value.value
        depth += 1
      end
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
