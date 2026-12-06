# frozen_string_literal: true

module Oxcel
  module Input
    ZIP_MAGIC = "PK\x03\x04".b.freeze
    OLE_MAGIC = "\xD0\xCF\x11\xE0".b.freeze

    module_function

    def zip_bytes?(value)
      value.is_a?(String) && value.b.start_with?(ZIP_MAGIC)
    end

    def spreadsheet_bytes?(value)
      return false unless value.is_a?(String)

      raw = value.b
      raw.start_with?(ZIP_MAGIC, OLE_MAGIC)
    end

    def coerce_path(path)
      path.respond_to?(:to_path) ? path.to_path.to_s : path.to_s
    end

    def ensure_open_stream!(source)
      raise IOError, "closed stream" if source.respond_to?(:closed?) && source.closed?
    end

    def rewind_io(io)
      return unless io.respond_to?(:rewind)
      return if io.respond_to?(:pos) && io.pos <= 0

      io.rewind
    rescue Errno::ESPIPE, IOError
      nil
    end

    def read_io_bytes(io, error_message: "IO stream returned nil", rewind: false)
      io.flush if io.respond_to?(:flush)
      rewind_io(io) if rewind
      data = io.read
      raise FileError, error_message unless data.is_a?(String)

      data.b
    end

    def resolve_source(path_or_io, io_error_message: "IO stream returned nil")
      ensure_open_stream!(path_or_io)

      if path_or_io.respond_to?(:to_path) && !path_or_io.is_a?(String)
        path = path_or_io.to_path&.to_s
        if path && !path.empty? && (!path_or_io.respond_to?(:read) || File.exist?(path))
          path_or_io.flush if path_or_io.respond_to?(:flush)
          [:path, path]
        elsif path_or_io.respond_to?(:read)
          [:bytes, read_io_bytes(path_or_io, error_message: io_error_message)]
        else
          [:path, path.to_s]
        end
      elsif path_or_io.respond_to?(:read)
        [:bytes, read_io_bytes(path_or_io, error_message: io_error_message)]
      else
        [:path, path_or_io.to_s]
      end
    end
  end
end
