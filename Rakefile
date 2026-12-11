# frozen_string_literal: true

require "bundler/gem_tasks"
require "rake/testtask"
require "rb_sys/extensiontask"

GEMSPEC = Gem::Specification.load("oxcel.gemspec")

PLATFORMS = %w[
  arm64-darwin
  x86_64-darwin
  x86_64-linux
  aarch64-linux
  x86_64-linux-musl
  aarch64-linux-musl
  x64-mingw-ucrt
].freeze

RbSys::ExtensionTask.new("oxcel", GEMSPEC) do |ext|
  ext.lib_dir = "lib/oxcel"
  ext.cross_compile = true
  ext.cross_platform = PLATFORMS
end

Rake::TestTask.new(:test) do |t|
  t.libs << "test"
  t.libs << "lib"
  t.test_files = FileList["test/**/*_test.rb"]
end

task test: :compile

namespace :test do
  Rake::TestTask.new(:gc_stress) do |t|
    t.libs << "test"
    t.libs << "lib"
    t.test_files = FileList["test/stress/gc_stress.rb"]
  end
end

task "test:gc_stress" => :compile
task default: :test
