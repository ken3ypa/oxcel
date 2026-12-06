# frozen_string_literal: true

require_relative "../oxcel"

module Oxcel
  # Rails integration:
  #   require "oxcel/rails"
  #
  # Automatically registers the :xlsx MIME type and ActionController renderer via Railtie.
  # Supports both Oxcel::Resource exporters and procedural builders:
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

    def self.install!
      if defined?(::Mime::Type) && !::Mime::Type.lookup_by_extension(:xlsx)
        ::Mime::Type.register(MIME_TYPE, :xlsx)
      end

      return unless defined?(::ActionController::Renderers)

      ::ActionController::Renderers.add(:xlsx) do |target, options|
        is_raw_xlsx = target.is_a?(String) && target.b.start_with?("PK\x03\x04".b)
        default_name = if target.respond_to?(:to_bytes) || target.respond_to?(:to_stream) || target.respond_to?(:call) || is_raw_xlsx
                         "export"
                       else
                         (target || "export").to_s
                       end
        raw_name = (options[:filename] || default_name).to_s
        cleaned_raw = raw_name.gsub(/[\u0000-\u001f\u007f"';]/, "").tr("\\", "/")
        name = File.basename(cleaned_raw).delete("/").strip
        name = "export" if name.empty? || name == "." || name == ".." || name.downcase == ".xlsx"
        name = "#{name}.xlsx" unless name.downcase.end_with?(".xlsx")

        raw_disp = (options[:disposition] || "attachment").to_s.delete("\r\n\0").strip.downcase
        disposition = %w[attachment inline].include?(raw_disp) ? raw_disp : "attachment"

        bytes = if target.respond_to?(:to_bytes)
                  target.to_bytes
                elsif target.respond_to?(:to_stream)
                  stream = target.to_stream
                  stream.rewind if stream.respond_to?(:rewind)
                  stream.read
                elsif is_raw_xlsx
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

        send_opts = { filename: name, type: MIME_TYPE, disposition: disposition }
        send_opts[:status] = options[:status] if options.key?(:status)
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
