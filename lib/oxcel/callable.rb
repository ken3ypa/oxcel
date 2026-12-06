# frozen_string_literal: true

module Oxcel
  module Callable
    module_function

    def to_callable(obj)
      obj.is_a?(Proc) || obj.is_a?(Method) ? obj : obj.method(:call)
    end

    def c_varargs_callable?(fn)
      fn.arity == -1 && fn.source_location.nil?
    end

    def positional_signature(params_spec)
      pos_count = params_spec.count { |type, _| type == :req || type == :opt }
      has_rest = params_spec.any? { |type, _| type == :rest }
      [pos_count, has_rest]
    end

    def filter_kwargs(params_spec, raw_params)
      return nil unless params_spec.any? { |type, _| %i[key keyreq keyrest].include?(type) }

      sym_params = (raw_params || {}).each_with_object({}) do |(key, value), acc|
        acc[key.to_sym] = value if key.is_a?(Symbol) || key.is_a?(String)
      end
      return sym_params if params_spec.any? { |type, _| type == :keyrest }

      allowed = params_spec.select { |type, _| type == :key || type == :keyreq }.map(&:last)
      sym_params.select { |key, _| allowed.include?(key) }
    end
  end
end
