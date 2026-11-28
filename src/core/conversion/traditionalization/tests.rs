use super::{Dictionary, convert_with_dictionaries, simplified_to_traditional};
use std::collections::HashMap;

fn dictionary(pairs: &[(&str, &str)]) -> Dictionary {
    let mut entries = HashMap::new();
    let mut min_key_len = usize::MAX;
    let mut max_key_len = 0;

    for (key, value) in pairs {
        let key: Vec<u16> = key.encode_utf16().collect();
        let value: Vec<u16> = value.encode_utf16().collect();
        min_key_len = min_key_len.min(key.len());
        max_key_len = max_key_len.max(key.len());
        entries.insert(key, value);
    }

    Dictionary {
        entries,
        min_key_len: if min_key_len == usize::MAX {
            0
        } else {
            min_key_len
        },
        max_key_len,
    }
}

#[test]
fn converts_frozen_simplified_to_traditional_examples() {
    assert_eq!(simplified_to_traditional("皇后头发发展"), "皇后頭髮發展");
    assert_eq!(
        simplified_to_traditional("干杯干燥干什么"),
        "乾杯乾燥幹什麼"
    );
    assert_eq!(simplified_to_traditional("家后"), "家後");
    assert_eq!(simplified_to_traditional("鼠标里面"), "鼠標裏面");
}

#[test]
fn selects_the_longest_match_anywhere_before_shorter_overlaps() {
    let phrases = dictionary(&[("ab", "X"), ("bcd", "Y")]);
    let characters = dictionary(&[]);

    assert_eq!(
        convert_with_dictionaries("abcd", &phrases, &characters),
        "aY"
    );
}

#[test]
fn ranks_overlapping_phrases_by_utf16_code_unit_length() {
    let phrases = dictionary(&[("ab", "X"), ("b🧋", "Y")]);
    let characters = dictionary(&[]);

    assert_eq!(
        convert_with_dictionaries("ab🧋", &phrases, &characters),
        "aY"
    );
}

#[test]
fn breaks_equal_length_overlaps_toward_the_leftmost_match() {
    let phrases = dictionary(&[("abc", "X"), ("bcd", "Y")]);
    let characters = dictionary(&[]);

    assert_eq!(
        convert_with_dictionaries("abcd", &phrases, &characters),
        "Xd"
    );
}

#[test]
fn applies_characters_only_to_original_unclaimed_spans() {
    let phrases = dictionary(&[("ab", "X")]);
    let characters = dictionary(&[("a", "A"), ("b", "B"), ("c", "C"), ("X", "Y")]);

    assert_eq!(
        convert_with_dictionaries("abc", &phrases, &characters),
        "XC"
    );
}

#[test]
fn character_matches_cannot_cross_a_phrase_claim() {
    let phrases = dictionary(&[("b", "X")]);
    let characters = dictionary(&[("ab", "Y")]);

    assert_eq!(convert_with_dictionaries("ab", &phrases, &characters), "aX");
}

#[test]
fn uses_the_first_ascii_space_delimited_dictionary_candidate() {
    let phrases = Dictionary::parse("甲\t乙 丙 \n");
    let characters = dictionary(&[]);

    assert_eq!(convert_with_dictionaries("甲", &phrases, &characters), "乙");
}

#[test]
fn preserves_sentence_separators_including_python_extra_whitespace() {
    let phrases = dictionary(&[("ab", "X")]);
    let characters = dictionary(&[("a", "A"), ("b", "B"), ("c", "C"), ("d", "D"), ("e", "E")]);

    assert_eq!(
        convert_with_dictionaries("a\r\nb\tc\u{001c}d\u{001f}e", &phrases, &characters),
        "A\r\nB\tC\u{001c}D\u{001f}E"
    );
    assert_eq!(
        convert_with_dictionaries("a\tb", &phrases, &dictionary(&[])),
        "a\tb"
    );
}

#[test]
fn preserves_empty_unknown_ascii_and_emoji() {
    assert_eq!(simplified_to_traditional(""), "");
    assert_eq!(simplified_to_traditional("AbC 0123 🧋🚀"), "AbC 0123 🧋🚀");
}

#[test]
fn matches_astral_keys_and_emits_astral_values() {
    let phrases = dictionary(&[("🧋", "🍵"), ("xy", "𠮷")]);
    let characters = dictionary(&[]);

    assert_eq!(
        convert_with_dictionaries("🧋xy", &phrases, &characters),
        "🍵𠮷"
    );
}

#[test]
fn processes_long_spans_without_recursive_conversion() {
    let phrases = dictionary(&[]);
    let characters = dictionary(&[("a", "x")]);
    let input = "a".repeat(20_000);
    let expected = "x".repeat(20_000);

    let actual = convert_with_dictionaries(&input, &phrases, &characters);
    let first_mismatch = actual
        .chars()
        .zip(expected.chars())
        .position(|(actual, expected)| actual != expected);
    assert!(
        actual == expected,
        "long span output differed at character {first_mismatch:?}; actual length {}, expected length {}",
        actual.len(),
        expected.len()
    );
}
