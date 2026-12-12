# frozen_string_literal: true

module AdversarialValues
  module_function

  def strings
    [
      "",
      "plain ascii",
      " leading space",
      "trailing space ",
      "  both spaces  ",
      "日本語テスト",
      "漢字とカナとひらがな",
      "emoji 🚀🎉👨‍👩‍👧‍👦 end",
      "line1\nline2",
      "line1\r\nline2",
      "line1\rline2",
      "\r",
      "\n",
      "\r\n",
      "\tindented",
      "a\tb",
      "_x0041_",
      "_x000D_",
      "_x000d_",
      "_x005F_x0041_",
      "_x005f_x0041_",
      "prefix_x0041_suffix",
      "_x0041__x0042_",
      "_xGGGG_",
      "_x004_",
      "=SUM(A1:A10)",
      "+1+2",
      "-100",
      "@SUM(1,2)",
      "\t=cmd",
      "\r=cmd",
      "\n=cmd",
      "<tag attr=\"val\">&'quote'</tag>",
      "ampersand &amp; literal",
      "a\x00b",
      "a\x01b\x0Bc\x0Cd\x1Fe",
      "\x00=SUM(1,2)",
      "\x01+123",
      "a" * 100
    ].freeze
  end

  def numbers
    [
      0,
      1,
      -1,
      42,
      -999_999,
      (1 << 53) - 1,
      -(1 << 53) + 1,
      0.0,
      -0.0,
      3.14159,
      -0.000125,
      1.0e10
    ].freeze
  end

  def booleans
    [true, false].freeze
  end

  def all_scalar_values
    (strings + numbers + booleans + [nil]).freeze
  end

  def random_string(rng)
    pool = [
      "abc", "日本語", "🚀", "_x0041_", "_x000D_", "_x005F_x0041_",
      "\r", "\n", "\r\n", "\t", " ", "=", "+", "-", "@",
      "<", ">", "&", "\"", "'", "\x00", "\x01", "\x0B", "\x1F"
    ]
    count = rng.rand(1..6)
    Array.new(count) { pool[rng.rand(pool.size)] }.join
  end
end
