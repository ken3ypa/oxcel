# frozen_string_literal: true

require "minitest/autorun"
require "stringio"
require "oxcel"
require "oxcel/rails"

class RailsStreamingTest < Minitest::Test
  class SampleExporter
    include Oxcel::Exporter

    sheet_name "Orders"
    constant_memory true

    column :id, header: "ID"
    column :name, header: "Name"
  end

  def with_installed_renderer
    fake_renderers = Module.new do
      define_singleton_method(:add) do |key, &block|
        @handlers ||= {}
        @handlers[key] = block
      end
      define_singleton_method(:handler) { |key| @handlers[key] }
    end

    orig_ac = Object.const_get(:ActionController) if Object.const_defined?(:ActionController)
    stub_ac = Module.new
    stub_ac.const_set(:Renderers, fake_renderers)
    Object.const_set(:ActionController, stub_ac) unless orig_ac
    begin
      Oxcel::Rails.install!
      yield fake_renderers.handler(:xlsx)
    ensure
      Object.send(:remove_const, :ActionController) unless orig_ac
    end
  end

  def build_streaming_host
    Class.new do
      attr_reader :headers, :sent
      attr_accessor :content_type, :status, :response_body

      def initialize
        @headers = {}
      end

      def send_data(bytes, **opts)
        @sent = { bytes: bytes, opts: opts }
      end
    end.new
  end

  def test_stream_true_streams_exporter_via_tempfile_and_cleans_up_on_close
    rows = [
      Struct.new(:id, :name).new(1, "Alice"),
      Struct.new(:id, :name).new(2, "太郎")
    ]
    exporter = SampleExporter.new(rows)

    with_installed_renderer do |handler|
      host = build_streaming_host
      host.instance_exec(
        exporter,
        { filename: "売上_2026.xlsx", disposition: "inline", status: :created, stream: true },
        &handler
      )

      assert_nil host.sent
      assert_equal Oxcel::Rails::MIME_TYPE, host.content_type
      assert_equal :created, host.status
      assert_equal Oxcel::Rails::MIME_TYPE, host.headers["Content-Type"]
      assert_includes host.headers["Content-Disposition"], "inline;"
      assert_includes host.headers["Content-Disposition"], "filename*=UTF-8''"
      assert_operator host.headers["Content-Length"].to_i, :>, 0

      body = host.response_body
      tempfile_path = body.instance_variable_get(:@tempfile).path
      assert File.exist?(tempfile_path)

      chunks = []
      body.each { |chunk| chunks << chunk }
      bytes = chunks.join
      assert_equal host.headers["Content-Length"].to_i, bytes.bytesize
      assert_equal [%w[ID Name], [1, "Alice"], [2, "太郎"]], Oxcel.read(StringIO.new(bytes), coerce_integers: true)

      body.close
      refute File.exist?(tempfile_path)
      body.close
    end
  end

  def test_stream_true_with_builder_forwards_strict_write_policies_and_cleans_up_on_error
    with_installed_renderer do |handler|
      host = build_streaming_host

      before_files = Dir.glob(File.join(Dir.tmpdir, "oxcel-rails-*.xlsx"))
      assert_raises(Oxcel::DataLossError) do
        host.instance_exec(
          "report",
          {
            stream: true,
            strict: true,
            builder: ->(wb) { wb.add_sheet("S") { |s| s.add_row([9_007_199_254_740_993]) } }
          },
          &handler
        )
      end
      after_files = Dir.glob(File.join(Dir.tmpdir, "oxcel-rails-*.xlsx"))
      assert_equal before_files, after_files
    end
  end

  def test_stream_true_supports_io_and_raw_bytes
    raw = Oxcel.to_bytes { |wb| wb.add_sheet("S") { |s| s.add_row(["ok"]) } }

    with_installed_renderer do |handler|
      [StringIO.new(raw), raw].each do |target|
        host = build_streaming_host
        host.instance_exec(target, { filename: "sample", stream: true }, &handler)
        body = host.response_body
        path = body.instance_variable_get(:@tempfile).path
        chunks = body.each.to_a.join
        body.close

        refute File.exist?(path)
        assert_equal [["ok"]], Oxcel.read(StringIO.new(chunks))
      end
    end
  end

  def test_default_stream_false_uses_send_data_and_forwards_strict_policy
    with_installed_renderer do |handler|
      host = build_streaming_host
      assert_raises(Oxcel::DataLossError) do
        host.instance_exec(
          "report",
          {
            strict: true,
            builder: ->(wb) { wb.add_sheet("S") { |s| s.add_row([9_007_199_254_740_993]) } }
          },
          &handler
        )
      end
    end
  end
end
