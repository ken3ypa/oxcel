# frozen_string_literal: true

require_relative "../oxcel"

module Oxcel
  # Rails integration:
  #   require "oxcel/rails"
  #
  # Automatically registers the :xlsx MIME type and ActionController renderer via Railtie.
  # Supports both Oxcel::Resource exporters and procedural builders:
  #
  #   render xlsx: OrderExporter.new(Order.find_each), filename: "orders.xlsx"
  #
  #   render xlsx: "report", filename: "sales.xlsx", builder: ->(wb) { ... }
  module Rails
    MIME_TYPE = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"

    def self.install!
      if defined?(::Mime::Type) && !::Mime::Type.lookup_by_extension(:xlsx)
        ::Mime::Type.register(MIME_TYPE, :xlsx)
      end

      return unless defined?(::ActionController::Renderers)

      ::ActionController::Renderers.add(:xlsx) do |target, options|
        default_name = target.respond_to?(:to_bytes) ? "export" : (target || "export").to_s
        name = (options[:filename] || default_name).to_s
        name = "#{name}.xlsx" unless name.end_with?(".xlsx")

        bytes = if target.respond_to?(:to_bytes)
                  target.to_bytes
                else
                  constant_memory = options.fetch(:constant_memory, true)
                  Oxcel.to_bytes(constant_memory: constant_memory) do |wb|
                    if options[:builder].respond_to?(:call)
                      options[:builder].call(wb)
                    elsif block_given?
                      yield wb
                    end
                  end
                end

        send_data(bytes, type: MIME_TYPE, disposition: "attachment; filename=\"#{name}\"")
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
