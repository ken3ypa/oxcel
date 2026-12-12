use std::borrow::Cow;
use std::fmt::Write as _;

/// Maximum number of UTF-16 code units Excel allows in a single text cell.
pub const MAX_EXCEL_STRING_UTF16_UNITS: usize = 32_767;

/// Maximum absolute integer representable without precision loss in IEEE 754 f64 (2^53).
pub const MAX_SAFE_EXCEL_INTEGER: u64 = 1u64 << 53;

/// Number of microseconds in a 24-hour day.
pub const USEC_PER_DAY: u64 = 86_400_000_000;

/// Converts an Excel fractional day serial in `[0.0, 1.0)` into `(hour, minute, second, usec)`.
/// Returns `None` if `serial` is outside `[0.0, 1.0)` or non-finite.
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "serial is validated to [0.0, 1.0) so rounded microseconds fit in u64 and components fit in u32"
)]
pub fn serial_to_time_of_day_parts(serial: f64) -> Option<(u32, u32, u32, u32)> {
    if !serial.is_finite() || !(0.0..1.0).contains(&serial) {
        return None;
    }
    let total_usec = ((serial * (USEC_PER_DAY as f64)).round() as u64).min(USEC_PER_DAY - 1);
    let hour = (total_usec / 3_600_000_000) as u32;
    let rem = total_usec % 3_600_000_000;
    let minute = (rem / 60_000_000) as u32;
    let rem = rem % 60_000_000;
    let second = (rem / 1_000_000) as u32;
    let usec = (rem % 1_000_000) as u32;
    Some((hour, minute, second, usec))
}

/// Converts `(hour, minute, second, usec)` into an Excel fractional day serial in `[0.0, 1.0)`.
/// Returns `None` if any component is out of range.
#[must_use]
pub fn time_of_day_parts_to_serial(hour: u32, minute: u32, second: u32, usec: u32) -> Option<f64> {
    if hour > 23 || minute > 59 || second > 59 || usec > 999_999 {
        return None;
    }
    let total_usec = u64::from(hour) * 3_600_000_000
        + u64::from(minute) * 60_000_000
        + u64::from(second) * 1_000_000
        + u64::from(usec);
    Some((total_usec as f64) / (USEC_PER_DAY as f64))
}

/// Converts an Excel duration serial (days, signed) into signed total microseconds.
/// Returns `None` if `serial` is non-finite or overflows `i64`.
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    reason = "guarded by is_finite and strict i64 range bounds"
)]
pub fn serial_to_duration_usec(serial: f64) -> Option<i64> {
    let total_usec_f = (serial * (USEC_PER_DAY as f64)).round();
    if total_usec_f.is_finite()
        && total_usec_f >= (i64::MIN as f64)
        && total_usec_f < (i64::MAX as f64)
    {
        Some(total_usec_f as i64)
    } else {
        None
    }
}

/// Converts signed total microseconds into an Excel duration serial (days).
#[must_use]
pub fn duration_usec_to_serial(total_usec: i64) -> f64 {
    (total_usec as f64) / (USEC_PER_DAY as f64)
}

/// Policy for handling cell strings that exceed Excel's UTF-16 code-unit limit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TruncatePolicy {
    /// Silently truncate strings to the UTF-16 limit.
    #[default]
    Truncate,
    /// Truncate strings and emit a warning.
    Warn,
    /// Reject strings that exceed the UTF-16 limit with an error.
    Raise,
}

impl TruncatePolicy {
    /// Returns the canonical lowercase string name for this policy.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Truncate => "truncate",
            Self::Warn => "warn",
            Self::Raise => "raise",
        }
    }
}

/// Policy for handling integers whose magnitude exceeds 2^53 (IEEE 754 exact integer limit).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LargeIntegerPolicy {
    /// Convert to IEEE 754 float (Excel default, may lose precision).
    #[default]
    Float,
    /// Write large integers as exact decimal text strings.
    String,
    /// Raise an error instead of losing integer precision.
    Raise,
}

impl LargeIntegerPolicy {
    /// Returns the canonical lowercase string name for this policy.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Float => "float",
            Self::String => "string",
            Self::Raise => "raise",
        }
    }
}

/// Returns true if `value` can be represented exactly in IEEE 754 f64 without rounding.
#[must_use]
pub const fn is_safe_excel_i64(value: i64) -> bool {
    value.unsigned_abs() <= MAX_SAFE_EXCEL_INTEGER
}

/// Shared string normalization policy applied across Writer and Template backends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExcelStringPolicy {
    /// Whether to neutralize leading spreadsheet formula triggers (`=`, `+`, `-`, `@`, `\t`, `\r`, `\n`).
    pub escape_formulas: bool,
    /// Maximum UTF-16 code units allowed in a cell string.
    pub max_utf16_units: usize,
    /// How to handle strings exceeding `max_utf16_units`.
    pub on_truncate: TruncatePolicy,
}

impl ExcelStringPolicy {
    /// Creates a policy with the standard Excel 32,767 UTF-16 code-unit limit.
    #[must_use]
    pub const fn new(escape_formulas: bool) -> Self {
        Self {
            escape_formulas,
            max_utf16_units: MAX_EXCEL_STRING_UTF16_UNITS,
            on_truncate: TruncatePolicy::Truncate,
        }
    }

    /// Creates a policy with the standard Excel limit and explicit truncation behavior.
    #[must_use]
    pub const fn with_truncate(escape_formulas: bool, on_truncate: TruncatePolicy) -> Self {
        Self {
            escape_formulas,
            max_utf16_units: MAX_EXCEL_STRING_UTF16_UNITS,
            on_truncate,
        }
    }
}

/// Result of applying [`ExcelStringPolicy`] to a cell string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalizedExcelString<'a> {
    /// Normalized string ready for Excel cell storage.
    pub text: Cow<'a, str>,
    /// True if the string was truncated to fit within `max_utf16_units`.
    pub truncated: bool,
    /// Original UTF-16 code-unit length when `truncated` is true (0 otherwise).
    pub original_utf16_units: usize,
}

fn is_plain_signed_number(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() < 2 || !matches!(bytes[0], b'+' | b'-') {
        return false;
    }
    let mut seen_dot = false;
    let mut digits_before_dot = 0usize;
    let mut digits_after_dot = 0usize;
    for &b in &bytes[1..] {
        if b.is_ascii_digit() {
            if seen_dot {
                digits_after_dot += 1;
            } else {
                digits_before_dot += 1;
            }
        } else if b == b'.' && !seen_dot && digits_before_dot > 0 {
            seen_dot = true;
        } else {
            return false;
        }
    }
    digits_before_dot > 0 && (!seen_dot || digits_after_dot > 0)
}

/// Returns true if `s` starts (ignoring leading XML-illegal ASCII control bytes) with a formula trigger.
#[must_use]
pub fn needs_formula_escape(s: &str) -> bool {
    if is_plain_signed_number(s) {
        return false;
    }
    let first_significant = s
        .bytes()
        .find(|&b| b >= 0x20 || matches!(b, b'\t' | b'\r' | b'\n'));
    matches!(
        first_significant,
        Some(b'=' | b'+' | b'-' | b'@' | b'\t' | b'\r' | b'\n')
    )
}

/// Prepends a leading apostrophe when `s` would otherwise be interpreted as a spreadsheet formula.
#[must_use]
pub fn escape_formula_str(s: &str) -> Cow<'_, str> {
    if needs_formula_escape(s) {
        Cow::Owned(format!("'{s}"))
    } else {
        Cow::Borrowed(s)
    }
}

/// Returns the byte length prefix of `input` that fits within `max_units` UTF-16 code units.
#[must_use]
pub fn utf16_truncate_byte_len(input: &str, max_units: usize) -> usize {
    let mut used = 0usize;
    for (byte_idx, ch) in input.char_indices() {
        let w = ch.len_utf16();
        if used + w > max_units {
            return byte_idx;
        }
        used += w;
    }
    input.len()
}

/// Truncates `input` without allocating to fit within `max_units` UTF-16 code units.
#[must_use]
pub fn truncate_utf16(input: &str, max_units: usize) -> &str {
    &input[..utf16_truncate_byte_len(input, max_units)]
}

/// Applies the shared Excel string policy and enforces `policy.on_truncate`.
///
/// # Errors
/// Returns an error message when `policy.on_truncate` is [`TruncatePolicy::Raise`] and the string
/// exceeds `policy.max_utf16_units`.
pub fn normalize_excel_string_checked(
    input: &str,
    policy: ExcelStringPolicy,
) -> Result<NormalizedExcelString<'_>, String> {
    let escaped = if policy.escape_formulas {
        escape_formula_str(input)
    } else {
        Cow::Borrowed(input)
    };
    let end_byte = utf16_truncate_byte_len(&escaped, policy.max_utf16_units);
    if end_byte == escaped.len() {
        return Ok(NormalizedExcelString {
            text: escaped,
            truncated: false,
            original_utf16_units: 0,
        });
    }
    let original_utf16_units = escaped.encode_utf16().count();
    if policy.on_truncate == TruncatePolicy::Raise {
        return Err(format!(
            "cell string exceeds Excel's {} UTF-16 character limit (got {original_utf16_units})",
            policy.max_utf16_units
        ));
    }
    let text = match escaped {
        Cow::Borrowed(s) => Cow::Borrowed(&s[..end_byte]),
        Cow::Owned(mut s) => {
            s.truncate(end_byte);
            Cow::Owned(s)
        }
    };
    Ok(NormalizedExcelString {
        text,
        truncated: true,
        original_utf16_units,
    })
}

/// Applies the shared Excel string policy (formula escaping and UTF-16 truncation) without XML escaping.
#[must_use]
pub fn normalize_excel_string(input: &str, policy: ExcelStringPolicy) -> Cow<'_, str> {
    let truncate_policy = ExcelStringPolicy {
        on_truncate: TruncatePolicy::Truncate,
        ..policy
    };
    match normalize_excel_string_checked(input, truncate_policy) {
        Ok(res) => res.text,
        Err(_) => unreachable!("TruncatePolicy::Truncate never errors"),
    }
}

fn is_st_xstring_escape_at(bytes: &[u8], i: usize) -> bool {
    i + 7 <= bytes.len()
        && bytes[i] == b'_'
        && bytes[i + 1] == b'x'
        && bytes[i + 2].is_ascii_hexdigit()
        && bytes[i + 3].is_ascii_hexdigit()
        && bytes[i + 4].is_ascii_hexdigit()
        && bytes[i + 5].is_ascii_hexdigit()
        && bytes[i + 6] == b'_'
}

fn needs_st_xstring_char_escape(ch: char) -> bool {
    let cp = ch as u32;
    cp == 0x0D
        || cp < 0x09
        || cp == 0x0B
        || cp == 0x0C
        || (0x0E..0x20).contains(&cp)
        || cp == 0xFFFE
        || cp == 0xFFFF
}

/// Encodes a string according to OOXML `ST_Xstring` (ECMA-376 Part 1 §22.9.2.19):
/// escapes literal `_xHHHH_` sequences as `_x005F_xHHHH_`, `\r` as `_x000D_`,
/// and XML 1.0 illegal control characters as `_xHHHH_`.
#[must_use]
pub fn encode_st_xstring(input: &str) -> Cow<'_, str> {
    let bytes = input.as_bytes();
    let mut first_special: Option<usize> = None;
    for (idx, ch) in input.char_indices() {
        if needs_st_xstring_char_escape(ch) || (ch == '_' && is_st_xstring_escape_at(bytes, idx)) {
            first_special = Some(idx);
            break;
        }
    }
    let Some(start_idx) = first_special else {
        return Cow::Borrowed(input);
    };

    let mut out = String::with_capacity(input.len() + 16);
    out.push_str(&input[..start_idx]);
    for (idx, ch) in input[start_idx..].char_indices() {
        let abs_idx = start_idx + idx;
        if needs_st_xstring_char_escape(ch) {
            let _ = write!(out, "_x{:04X}_", ch as u32);
        } else if ch == '_' && is_st_xstring_escape_at(bytes, abs_idx) {
            out.push_str("_x005F_");
        } else {
            out.push(ch);
        }
    }
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_st_xstring_preserves_plain_and_escapes_specials() {
        assert!(matches!(encode_st_xstring("hello 世界"), Cow::Borrowed(_)));
        assert_eq!(encode_st_xstring("_x0041_"), "_x005F_x0041_");
        assert_eq!(encode_st_xstring("_x000d_"), "_x005F_x000d_");
        assert_eq!(
            encode_st_xstring("_x005F_x0041_"),
            "_x005F_x005F_x005F_x0041_"
        );
        assert_eq!(
            encode_st_xstring("_x0041__x0042_"),
            "_x005F_x0041__x005F_x0042_"
        );
        assert_eq!(encode_st_xstring("a\r\nb"), "a_x000D_\nb");
        assert_eq!(encode_st_xstring("a\x00\x0Bb"), "a_x0000__x000B_b");
        assert_eq!(encode_st_xstring("_xGGGG_"), "_xGGGG_");
    }

    #[test]
    fn normalize_excel_string_escapes_and_truncates_utf16() {
        let policy = ExcelStringPolicy::new(true);
        assert_eq!(normalize_excel_string("\x00=1+1", policy), "'\x00=1+1");
        let small_policy = ExcelStringPolicy {
            escape_formulas: false,
            max_utf16_units: 3,
            on_truncate: TruncatePolicy::Truncate,
        };
        assert_eq!(normalize_excel_string("a😀b", small_policy), "a😀");
        assert_eq!(normalize_excel_string("😀😀", small_policy), "😀");

        let raise_policy = ExcelStringPolicy {
            escape_formulas: false,
            max_utf16_units: 3,
            on_truncate: TruncatePolicy::Raise,
        };
        assert!(normalize_excel_string_checked("a😀", raise_policy).is_ok());
        assert!(normalize_excel_string_checked("a😀b", raise_policy).is_err());

        let warn_policy = ExcelStringPolicy {
            escape_formulas: false,
            max_utf16_units: 3,
            on_truncate: TruncatePolicy::Warn,
        };
        let warned = normalize_excel_string_checked("a😀b", warn_policy).unwrap();
        assert!(warned.truncated);
        assert_eq!(warned.original_utf16_units, 4);
        assert_eq!(warned.text, "a😀");

        assert!(is_safe_excel_i64(1i64 << 53));
        assert!(is_safe_excel_i64(-(1i64 << 53)));
        assert!(!is_safe_excel_i64((1i64 << 53) + 1));
        assert!(!is_safe_excel_i64(-(1i64 << 53) - 1));
        assert!(!is_safe_excel_i64(i64::MIN));
    }

    #[test]
    fn needs_formula_escape_allows_plain_signed_numbers_and_escapes_formulas() {
        assert!(!needs_formula_escape("-1"));
        assert!(!needs_formula_escape("+2"));
        assert!(!needs_formula_escape("-100.25"));
        assert!(!needs_formula_escape("+0.5"));

        assert!(needs_formula_escape("=1"));
        assert!(needs_formula_escape("=SUM(A1:A2)"));
        assert!(needs_formula_escape("+cmd|' /C calc'!A0"));
        assert!(needs_formula_escape("-2+3"));
        assert!(needs_formula_escape("+1+2"));
        assert!(needs_formula_escape("@SUM(1,2)"));
        assert!(needs_formula_escape("-"));
        assert!(needs_formula_escape("+"));
        assert!(needs_formula_escape("-1."));
        assert!(needs_formula_escape("-.5"));
        assert!(needs_formula_escape("-1e5"));
        assert!(needs_formula_escape("\x01+123"));
        assert!(needs_formula_escape("\t-1"));
    }
}
