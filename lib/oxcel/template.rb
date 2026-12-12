# frozen_string_literal: true

module Oxcel
  # High-speed Rust-backed `.xlsx` template fill engine.
  # Preserves styles, borders, embedded logos, print settings, and merged cells
  # while replacing `{{scalar}}` / `{{nested.key}}` placeholders and expanding
  # repeating table rows (`{{items.name}}`, `{{items.amount}}`) with automatic
  # row/merge-range shifting.
  module Template
    module_function

    def render_bytes(template, data = {}, escape_formulas: nil, large_integers: nil, on_truncate: nil, strict: false)
      bytes = read_template_bytes(template)
      scalars, tables = partition_data(data)
      cfg = Oxcel.config
      escape = escape_formulas.nil? ? !!cfg.escape_formulas : !!escape_formulas
      large_int = if large_integers.nil?
                    strict ? :raise : cfg.large_integers
                  else
                    Configuration.normalize_large_integers(large_integers)
                  end
      truncate_mode = if on_truncate.nil?
                        strict ? :raise : cfg.on_truncate
                      else
                        Configuration.normalize_on_truncate(on_truncate)
                      end
      NativeTemplate.render_bytes(bytes, scalars, tables, escape, large_int.to_s, truncate_mode.to_s)
    end

    def render(template, data = {}, to:, escape_formulas: nil, large_integers: nil, on_truncate: nil, strict: false)
      bytes = render_bytes(
        template,
        data,
        escape_formulas: escape_formulas,
        large_integers: large_integers,
        on_truncate: on_truncate,
        strict: strict
      )
      target = Input.coerce_path(to)
      begin
        File.binwrite(target, bytes)
      rescue SystemCallError => error
        raise FileError, "Failed to write rendered template to #{target.inspect}: #{error.message}"
      end
      to
    end

    def read_template_bytes(template)
      raise TypeError, "Oxcel::Reader cannot be passed as a template" if template.is_a?(Reader)
      return template.b if Input.zip_bytes?(template)
      if template.is_a?(String) && template.b.include?("\x00".b)
        raise FileError, "Invalid xlsx template bytes"
      end

      kind, payload = Input.resolve_source(template, io_error_message: "Template IO returned nil")
      kind == :bytes ? payload : File.binread(payload)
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
