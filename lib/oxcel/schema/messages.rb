# frozen_string_literal: true

module Oxcel
  module Schema
    module Messages
      DEFAULT_LOCALE = :en

      CATALOG = {
        en: {
          missing_header: "required header %{header} not found",
          no_matching_headers: "no matching headers found for schema columns",
          formula_error: "cell contains Excel formula error %{error}",
          required: "is required",
          invalid_integer: "must be an integer",
          invalid_float: "must be a number",
          invalid_decimal: "must be a decimal number",
          invalid_date: "must be a valid date",
          invalid_datetime: "must be a valid datetime",
          invalid_boolean: "must be a boolean",
          inclusion: "must be one of: %{allowed}",
          pattern: "does not match expected pattern %{pattern}",
          min: "must be >= %{min}",
          max: "must be <= %{max}",
          duplicate: "duplicate value (first seen at row %{first_row})",
          invalid: "is invalid"
        }.freeze,
        ja: {
          missing_header: "必須ヘッダー %{header} が見つかりません",
          no_matching_headers: "スキーマ列に一致するヘッダーが見つかりません",
          formula_error: "セルにExcel数式エラー %{error} が含まれています",
          required: "必須項目です",
          invalid_integer: "整数で入力してください",
          invalid_float: "数値で入力してください",
          invalid_decimal: "十進数値で入力してください",
          invalid_date: "有効な日付で入力してください",
          invalid_datetime: "有効な日時で入力してください",
          invalid_boolean: "真偽値で入力してください",
          inclusion: "次のいずれかを指定してください: %{allowed}",
          pattern: "期待される形式 %{pattern} に一致しません",
          min: "%{min} 以上で入力してください",
          max: "%{max} 以下で入力してください",
          duplicate: "値が重複しています（最初の出現: %{first_row}行目）",
          invalid: "不正な値です"
        }.freeze
      }.freeze

      ERROR_SHEET_HEADERS = {
        en: %w[Cell Row Column Code Value Message].freeze,
        ja: %w[セル 行 列名 エラーコード 入力値 メッセージ].freeze
      }.freeze

      @custom_catalogs = {}

      class << self
        def register(locale, translations)
          loc = normalize_locale(locale)
          raise ArgumentError, "translations must be a Hash" unless translations.is_a?(Hash)

          normalized = translations.each_with_object({}) do |(k, v), acc|
            acc[k.to_sym] = v.to_s.dup.freeze
          end
          @custom_catalogs[loc] = (@custom_catalogs[loc] || {}).merge(normalized).freeze
        end

        def reset_custom_catalogs!
          @custom_catalogs.clear
        end

        def available_locales
          (CATALOG.keys | @custom_catalogs.keys)
        end

        def normalize_locale(locale)
          return DEFAULT_LOCALE if locale.nil?

          unless locale.is_a?(Symbol) || locale.is_a?(String)
            raise ArgumentError, "invalid locale: #{locale.inspect} (expected Symbol or String)"
          end

          str = locale.to_s.strip
          raise ArgumentError, "locale cannot be empty" if str.empty?

          str.downcase.tr("_", "-").to_sym
        end

        def format(code, locale: nil, **params)
          sym_code = code.to_sym
          template = lookup(sym_code, locale)
          return sym_code.to_s if template.nil?
          return template if params.empty?

          template.gsub(/%\{([a-zA-Z0-9_]+)\}/) do |match|
            key = Regexp.last_match(1).to_sym
            params.key?(key) ? params[key].to_s : match
          end
        end

        def error_sheet_headers(locale: nil)
          loc = resolve_locale_key(locale, ERROR_SHEET_HEADERS)
          ERROR_SHEET_HEADERS[loc] || ERROR_SHEET_HEADERS[DEFAULT_LOCALE]
        end

        private

        def lookup(code, locale)
          loc = normalize_locale(locale.nil? ? Oxcel.config.locale : locale)
          candidates = locale_fallback_chain(loc)

          candidates.each do |cand|
            custom = @custom_catalogs[cand]
            return custom[code] if custom && custom.key?(code)

            builtin = CATALOG[cand]
            return builtin[code] if builtin && builtin.key?(code)
          end
          nil
        end

        def resolve_locale_key(locale, table)
          loc = normalize_locale(locale.nil? ? Oxcel.config.locale : locale)
          locale_fallback_chain(loc).find { |cand| table.key?(cand) } || DEFAULT_LOCALE
        end

        def locale_fallback_chain(loc)
          chain = [loc]
          str = loc.to_s
          if str.include?("-")
            base = str.split("-", 2).first.to_sym
            chain << base unless chain.include?(base)
          end
          chain << DEFAULT_LOCALE unless chain.include?(DEFAULT_LOCALE)
          chain
        end
      end
    end
  end
end
