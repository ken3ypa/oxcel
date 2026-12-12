#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "Property test harness"
)]

use oxcel_core::template::formula::{rewrite_formula_refs, tokenize_formula, RowTransformMap};
use proptest::prelude::*;

fn shifted_row_map(orig_row: u32, delta: i64) -> RowTransformMap {
    let mut map = RowTransformMap::new();
    let new_row = u32::try_from(i64::from(orig_row) + delta).unwrap();
    map.record_mapped(orig_row, new_row, new_row, delta);
    map
}

fn non_cell_identifier_strategy() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("売上A1".to_string()),
        Just("合計B2".to_string()),
        Just("顧客_C3".to_string()),
        Just("A1.rate".to_string()),
        Just("B2.tax_rate".to_string()),
        Just("item.C3".to_string()),
        Just("foo.bar.D4".to_string()),
        Just("rate_A1".to_string()),
        Just("XFD1048577".to_string()),
        Just("Table1[A1]".to_string()),
        Just("Table1[[#This Row],[B2]]".to_string()),
        Just("[1]Sheet1!A1".to_string()),
        Just("'[ext.xlsx]Sheet1'!A1:B2".to_string()),
        Just("\"A1+B2\"".to_string()),
        Just("\"売上A1\"".to_string()),
        Just("LOG10(100)".to_string()),
        Just("ATAN2(1,2)".to_string()),
    ]
}

fn col_strategy() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("A".to_string()),
        Just("B".to_string()),
        Just("Z".to_string()),
        Just("AA".to_string()),
        Just("AZ".to_string()),
        Just("XFD".to_string()),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn non_cell_tokens_are_never_mutated_while_relative_cell_refs_shift(
        token in non_cell_identifier_strategy(),
        col in col_strategy(),
        base_row in 2u32..50u32,
        delta in 1i64..20i64,
    ) {
        let map = shifted_row_map(base_row, delta);
        let new_row = u32::try_from(i64::from(base_row) + delta).unwrap();
        let formula = format!("{token}+{col}{base_row}");
        let expected = format!("{token}+{col}{new_row}");
        let actual = rewrite_formula_refs(&formula, &map, Some("sheet1"), None, None);
        prop_assert_eq!(actual, expected);
    }

    #[test]
    fn standalone_non_cell_tokens_remain_unchanged(
        token in non_cell_identifier_strategy(),
        delta in 1i64..20i64,
    ) {
        let map = shifted_row_map(1, delta);
        let actual = rewrite_formula_refs(&token, &map, Some("sheet1"), None, None);
        prop_assert_eq!(actual, token);
    }

    #[test]
    fn range_and_row_range_shift_alongside_unicode_and_dotted_names(
        col1 in col_strategy(),
        col2 in col_strategy(),
        r1 in 2u32..30u32,
        span in 0u32..5u32,
        delta in 1i64..15i64,
    ) {
        let r2 = r1 + span;
        let mut map = RowTransformMap::new();
        map.record_mapped(1, 1, 1 + u32::try_from(delta).unwrap(), delta);
        let nr1 = u32::try_from(i64::from(r1) + delta).unwrap();
        let nr2 = u32::try_from(i64::from(r2) + delta).unwrap();

        let formula = format!("SUM(売上A1,A1.rate,{col1}{r1}:{col2}{r2},SUM({r1}:{r2}))");
        let expected = format!("SUM(売上A1,A1.rate,{col1}{nr1}:{col2}{nr2},SUM({nr1}:{nr2}))");
        let actual = rewrite_formula_refs(&formula, &map, Some("sheet1"), None, None);
        prop_assert_eq!(actual, expected);
    }

    #[test]
    fn tokenize_formula_is_always_lossless(formula in ".*") {
        let joined: String = tokenize_formula(&formula).iter().map(|t| t.raw()).collect();
        prop_assert_eq!(joined, formula);
    }
}

#[test]
fn shifts_only_cell_ref_in_mixed_unicode_and_dotted_formula() {
    let map = shifted_row_map(1, 1);
    assert_eq!(
        rewrite_formula_refs("=売上A1+A1.rate+A1", &map, Some("sheet1"), None, None),
        "=売上A1+A1.rate+A2"
    );
}
