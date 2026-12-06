# frozen_string_literal: true

require_relative "../oxcel"

module Oxcel
  # Rails integration:
  #   require "oxcel/rails"
  #
  # Automatically registers the :xlsx MIME type and ActionController renderer via Railtie.
  # Supports both Oxcel::Exporter exporters and procedural builders:
  #
  #   respond_to do |format|
  #     format.xlsx do
  #       render xlsx: OrderExporter.new(Order.find_each), filename: "orders.xlsx"
  #     end
  #   end
  #
  #   render xlsx: "report", filename: "sales.xlsx", builder: ->(workbook) { ... }
  module Rails
    MIME_TYPE = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"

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
          constant_memory = options.fetch(:constant_memory, nil)
          escape_formulas = options.fetch(:escape_formulas, nil)
          Oxcel.to_bytes(constant_memory: constant_memory, escape_formulas: escape_formulas) do |workbook|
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
    end
    private_constant :Renderer

    def self.install!
      if defined?(::Mime::Type) && !::Mime::Type.lookup_by_extension(:xlsx)
        ::Mime::Type.register(MIME_TYPE, :xlsx)
      end

      return unless defined?(::ActionController::Renderers)

      ::ActionController::Renderers.add(:xlsx) do |target, options|
        bytes, send_opts = Renderer.prepare(target, options)
        send_data(bytes, **send_opts)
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
