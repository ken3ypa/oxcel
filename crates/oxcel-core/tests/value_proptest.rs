use oxcel_core::value::{
    duration_usec_to_serial, escape_formula_str, needs_formula_escape, serial_to_duration_usec,
    serial_to_time_of_day_parts, time_of_day_parts_to_serial,
};
use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    #[test]
    fn time_of_day_serial_roundtrip_is_exact_bijection(
        hour in 0u32..=23,
        minute in 0u32..=59,
        second in 0u32..=59,
        usec in 0u32..=999_999,
    ) {
        let serial = time_of_day_parts_to_serial(hour, minute, second, usec).unwrap();
        prop_assert!((0.0..1.0).contains(&serial));
        let decoded = serial_to_time_of_day_parts(serial).unwrap();
        prop_assert_eq!(decoded, (hour, minute, second, usec));
    }

    #[test]
    fn serial_to_time_of_day_never_rolls_over_24h(bits in 0u64..0x3FF0_0000_0000_0000u64) {
        let serial = f64::from_bits(bits);
        if (0.0..1.0).contains(&serial) {
            let (h, m, s, u) = serial_to_time_of_day_parts(serial).unwrap();
            prop_assert!(h <= 23);
            prop_assert!(m <= 59);
            prop_assert!(s <= 59);
            prop_assert!(u <= 999_999);
        }
    }

    #[test]
    fn duration_serial_roundtrip_preserves_sign_and_microseconds(
        total_usec in -365i64 * 86_400_000_000..=365i64 * 86_400_000_000,
    ) {
        let serial = duration_usec_to_serial(total_usec);
        let decoded = serial_to_duration_usec(serial).unwrap();
        prop_assert!((decoded - total_usec).abs() <= 1);
    }

    #[test]
    fn formula_escape_never_misses_dangerous_prefixes(
        prefix in prop_oneof![
            Just("="),
            Just("@"),
            Just("\t"),
            Just("\r"),
            Just("\n"),
            Just("+cmd"),
            Just("-cmd"),
            Just("+1+"),
            Just("-2+"),
            Just("\x00="),
            Just("\x01+1"),
        ],
        tail in "[a-zA-Z0-9_ ()|,!+\\-]{0,16}",
    ) {
        let payload = format!("{prefix}{tail}");
        prop_assert!(needs_formula_escape(&payload), "expected escape for {payload:?}");
        prop_assert!(escape_formula_str(&payload).starts_with('\''));
    }

    #[test]
    fn formula_escape_allows_plain_signed_numbers(
        neg in any::<bool>(),
        int_part in 0u64..1_000_000_000,
        frac_part in prop::option::of(0u32..1_000_000),
    ) {
        let sign = if neg { "-" } else { "+" };
        let s = match frac_part {
            Some(f) => format!("{sign}{int_part}.{f}"),
            None => format!("{sign}{int_part}"),
        };
        prop_assert!(!needs_formula_escape(&s), "plain signed number should not escape: {s:?}");
    }
}
