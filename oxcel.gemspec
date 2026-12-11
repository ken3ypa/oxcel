# frozen_string_literal: true

require_relative "lib/oxcel/version"

Gem::Specification.new do |spec|
  spec.name = "oxcel"
  spec.version = Oxcel::VERSION
  spec.authors = ["ken3ypa"]
  spec.summary = "Fast, low-memory Excel (XLSX/XLS/XLSB/ODS) reader & writer for Ruby powered by Rust"
  spec.description = "Unified Rust-backed spreadsheet gem combining calamine (streaming reader) and rust_xlsxwriter (constant-memory writer) with Rails ergonomics."
  spec.homepage = "https://github.com/ken3ypa/oxcel"
  spec.license = "MIT"
  spec.required_ruby_version = ">= 3.3.0"

  spec.files = Dir[
    "exe/*",
    "lib/**/*.rb",
    "sig/**/*.rbs",
    "sig/manifest.yaml",
    "rbi/**/*.rbi",
    "docs/**/*.md",
    "skills/**/*.md",
    "crates/**/*.{rs,toml}",
    "ext/**/*.{rs,toml,rb}",
    "Cargo.toml",
    "Cargo.lock",
    "README.md",
    "CHANGELOG.md",
    "LICENSE.txt"
  ]
  spec.bindir = "exe"
  spec.executables = ["oxcel"]
  spec.require_paths = ["lib"]
  spec.extensions = ["ext/oxcel/extconf.rb"]

  spec.metadata = {
    "source_code_uri" => spec.homepage,
    "changelog_uri" => "#{spec.homepage}/blob/main/CHANGELOG.md",
    "bug_tracker_uri" => "#{spec.homepage}/issues",
    "rubygems_mfa_required" => "true"
  }

  spec.add_dependency "bigdecimal"
  spec.add_dependency "csv"
  spec.add_dependency "rb_sys", "~> 0.9"
end
