use liuflow::core::conversion::traditional_to_simplified;
use std::collections::HashMap;

const GENERATED_PAIRS: &str = include_str!("../../src/core/data/trad2simple.tsv");

#[test]
fn converts_traditional_fixture_to_simplified() {
    assert_eq!(traditional_to_simplified("對不對"), "对不对");
}

#[test]
fn preserves_ascii_case_digits_and_half_width_punctuation() {
    let input = "AbC xYz 0123,!?;:'\".-_()[]{}";
    assert_eq!(traditional_to_simplified(input), input);
}

#[test]
fn preserves_characters_not_present_in_the_table() {
    assert_eq!(traditional_to_simplified("🧋"), "🧋");
}

#[test]
fn duplicate_traditional_key_uses_its_first_source_mapping() {
    assert_eq!(traditional_to_simplified("\u{5cfd}"), "\u{5d03}");
}

#[test]
fn generated_table_keeps_the_aligned_source_length_and_first_mapping() {
    let rows: Vec<_> = GENERATED_PAIRS
        .lines()
        .filter(|row| !row.starts_with('#'))
        .collect();
    assert_eq!(rows.len(), 2705);

    let mut first_by_key = HashMap::new();
    for row in rows {
        let (traditional, simplified) = row
            .split_once('\t')
            .expect("each generated row should have two tab-separated fields");
        assert_eq!(traditional.chars().count(), 1);
        assert_eq!(simplified.chars().count(), 1);
        first_by_key.entry(traditional).or_insert(simplified);
    }

    for (traditional, simplified) in first_by_key {
        assert_eq!(traditional_to_simplified(traditional), simplified);
    }
}
