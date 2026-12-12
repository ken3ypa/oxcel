# frozen_string_literal: true

require "tempfile"
require "uri"
require_relative "../oxcel"

module Oxcel
  module Rails
    MIME_TYPE = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"

    class StreamingBody
      CHUNK_SIZE = 65_536

      def initialize(io, tempfile)
        @io = io
        @tempfile = tempfile
        @closed = false
      end

      def each
        return enum_for(:each) unless block_given?

        @io.rewind if @io.respond_to?(:rewind)
        while (chunk = @io.read(CHUNK_SIZE))
          yield chunk
        end
      end

      def close
        return if @closed

        @closed = true
        @io.close unless @io.closed?
      ensure
        @tempfile.close!
      end
    end
    private_constant :StreamingBody

    module Renderer
      module_function

      def prepare(target, options)
        raw_xlsx = Input.zip_bytes?(target)
        filename = sanitize_filename(target, options[:filename], raw_xlsx: raw_xlsx)
        disposition = normalize_disposition(options[:disposition])
        bytes = render_to_bytes(target, options, raw_xlsx: raw_xlsx)

        send_opts = { filename: filename, type: MIME_TYPE, disposition: disposition }
        send_opts[:status] = options[:status] if options.key?(:status)
        [bytes, send_opts]
      end

      def prepare_stream(target, options)
        raw_xlsx = Input.zip_bytes?(target)
        filename = sanitize_filename(target, options[:filename], raw_xlsx: raw_xlsx)
        disposition = normalize_disposition(options[:disposition])
        tempfile = Tempfile.new(["oxcel-rails-", ".xlsx"], binmode: true)
        io = nil

        begin
          render_to_tempfile(target, options, tempfile, raw_xlsx: raw_xlsx)
          path = tempfile.path
          size = File.size(path)
          io = File.open(path, "rb")
          body = StreamingBody.new(io, tempfile)
        rescue Exception # rubocop:disable Lint/RescueException
          io&.close unless io&.closed?
          tempfile.close!
          raise
        end

        headers = {
          "Content-Type" => MIME_TYPE,
          "Content-Disposition" => build_content_disposition(disposition, filename),
          "Content-Length" => size.to_s
        }
        stream_opts = { headers: headers, filename: filename, disposition: disposition }
        stream_opts[:status] = options[:status] if options.key?(:status)
        [body, stream_opts]
      end

      def build_content_disposition(disposition, filename)
        ascii_fallback = filename.encode("ASCII", invalid: :replace, undef: :replace, replace: "_").delete('"\\')
        encoded = URI.encode_uri_component(filename)
        %(#{disposition}; filename="#{ascii_fallback}"; filename*=UTF-8''#{encoded})
      end

      def sanitize_filename(target, explicit_filename, raw_xlsx:)
        default_name = if target.respond_to?(:to_bytes) || target.respond_to?(:to_stream) || target.respond_to?(:read) || target.respond_to?(:call) || raw_xlsx
                         "export"
                       else
                         (target || "export").to_s
                       end
        raw_name = (explicit_filename || default_name).to_s
        cleaned_raw = raw_name.gsub(/[\u0000-\u001f\u007f"';]/, "").tr("\\", "/")
        name = File.basename(cleaned_raw).delete("/").strip
        name = "export" if name.empty? || name == "." || name == ".." || name.downcase == ".xlsx"
        name.downcase.end_with?(".xlsx") ? name : "#{name}.xlsx"
      end

      def normalize_disposition(raw_disposition)
        cleaned = (raw_disposition || "attachment").to_s.delete("\r\n\0").strip.downcase
        %w[attachment inline].include?(cleaned) ? cleaned : "attachment"
      end

      def write_options_from(options)
        {
          constant_memory: options.fetch(:constant_memory, nil),
          escape_formulas: options.fetch(:escape_formulas, nil),
          large_integers: options.fetch(:large_integers, nil),
          on_truncate: options.fetch(:on_truncate, nil),
          strict: options.fetch(:strict, false)
        }
      end

      def render_to_bytes(target, options, raw_xlsx:)
        if target.respond_to?(:to_bytes)
          target.to_bytes
        elsif target.respond_to?(:to_stream)
          stream = target.to_stream
          stream.rewind if stream.respond_to?(:rewind)
          stream.read
        elsif target.respond_to?(:read)
          target.rewind if target.respond_to?(:rewind)
          target.read
        elsif raw_xlsx
          target.b
        elsif options[:builder].respond_to?(:call) || target.respond_to?(:call)
          Oxcel.to_bytes(**write_options_from(options)) do |workbook|
            if options[:builder].respond_to?(:call)
              options[:builder].call(workbook)
            else
              target.call(workbook)
            end
          end
        else
          raise ArgumentError, "render xlsx: requires an object responding to #to_bytes or #to_stream, raw XLSX bytes, a callable, or builder:"
        end
      end

      def render_to_tempfile(target, options, tempfile, raw_xlsx:)
        path = tempfile.path
        if target.respond_to?(:save)
          tempfile.close
          target.save(path)
        elsif options[:builder].respond_to?(:call) || target.respond_to?(:call)
          tempfile.close
          Oxcel.write(path, **write_options_from(options)) do |workbook|
            if options[:builder].respond_to?(:call)
              options[:builder].call(workbook)
            else
              target.call(workbook)
            end
          end
        elsif target.respond_to?(:to_stream)
          stream = target.to_stream
          stream.rewind if stream.respond_to?(:rewind)
          IO.copy_stream(stream, tempfile)
          tempfile.close
        elsif target.respond_to?(:read)
          target.rewind if target.respond_to?(:rewind)
          IO.copy_stream(target, tempfile)
          tempfile.close
        elsif target.respond_to?(:to_bytes)
          tempfile.write(target.to_bytes)
          tempfile.close
        elsif raw_xlsx
          tempfile.write(target.b)
          tempfile.close
        else
          raise ArgumentError, "render xlsx: requires an object responding to #save, #to_bytes, #to_stream, #read, raw XLSX bytes, a callable, or builder:"
        end
      end
    end
    private_constant :Renderer

    def self.install!
      if defined?(::Mime::Type) && !::Mime::Type.lookup_by_extension(:xlsx)
        ::Mime::Type.register(MIME_TYPE, :xlsx)
      end

      return unless defined?(::ActionController::Renderers)

      ::ActionController::Renderers.add(:xlsx) do |target, options|
        if options[:stream]
          body, stream_opts = Renderer.prepare_stream(target, options)
          stream_opts[:headers].each { |key, value| headers[key] = value }
          self.content_type = MIME_TYPE if respond_to?(:content_type=)
          self.status = stream_opts[:status] if stream_opts.key?(:status) && respond_to?(:status=)
          self.response_body = body
        else
          bytes, send_opts = Renderer.prepare(target, options)
          send_data(bytes, **send_opts)
        end
      end
    end

    if defined?(::Rails::Railtie)
      class Railtie < ::Rails::Railtie
        initializer "oxcel.register_renderer" do
          ActiveSupport.on_load(:action_controller) do
            Oxcel::Rails.install!
          end
        end
      end
    end
  end
end
