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
        default_name = target.respond_to?(:to_bytes) ? "export" : (target || "export").to_s
        name = (options[:filename] || default_name).to_s.delete("\r\n\0")
        name = "export" if name.empty?
        name = "#{name}.xlsx" unless name.downcase.end_with?(".xlsx")
        disposition = (options[:disposition] || "attachment").to_s

        bytes = if target.respond_to?(:to_bytes)
                  target.to_bytes
                else
                  constant_memory = options.fetch(:constant_memory, true)
                  escape_formulas = options.fetch(:escape_formulas, nil)
                  Oxcel.to_bytes(constant_memory: constant_memory, escape_formulas: escape_formulas) do |workbook|
                    if options[:builder].respond_to?(:call)
                      options[:builder].call(workbook)
                    elsif block_given?
                      yield workbook
                    end
                  end
                end

        send_data(bytes, filename: name, type: MIME_TYPE, disposition: disposition)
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
