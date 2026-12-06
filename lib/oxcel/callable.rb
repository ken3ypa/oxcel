# frozen_string_literal: true

module Oxcel
  module Callable
    module_function

    def to_callable(obj)
      obj.is_a?(Proc) || obj.is_a?(Method) ? obj : obj.method(:call)
    end

    def c_varargs_callable?(fn)
      fn.source_location.nil? && fn.arity < 0
    end

    def positional_signature(params_spec)
      pos_count = params_spec.count { |type, _| type == :req || type == :opt }
      has_rest = params_spec.any? { |type, _| type == :rest }
      [pos_count, has_rest]
    end

    def filter_kwargs(params_spec, raw_params)
      return nil unless params_spec.any? { |type, _| %i[key keyreq keyrest].include?(type) }

      sym_params = {}
      if raw_params.respond_to?(:each_pair)
        raw_params.each_pair do |key, value|
          sym_params[key.to_sym] = value if key.is_a?(Symbol) || key.is_a?(String)
        end
      elsif raw_params.respond_to?(:each)
        raw_params.each do |key, value|
          sym_params[key.to_sym] = value if key.is_a?(Symbol) || key.is_a?(String)
        end
      end
      return sym_params if params_spec.any? { |type, _| type == :keyrest }

      allowed = params_spec.select { |type, _| type == :key || type == :keyreq }.map(&:last)
      sym_params.select { |key, _| allowed.include?(key) }
    end
  end
end
