use std::{fs, path::Path};

use liuflow::core::dictionary::Dictionary;
use serde_json::Value;

#[test]
fn looks_up_case_insensitively_and_preserves_source_candidate_order() {
    let dictionary = Dictionary::from_json_str(r#"{"chardefs":{"abc":["first","second"]}}"#)
        .expect("valid dictionary should load");

    assert_eq!(
        dictionary.lookup("AbC"),
        Some(["first".to_owned(), "second".to_owned()].as_slice())
    );
}

#[test]
fn rejects_missing_chardefs_and_non_string_candidate_values() {
    assert!(Dictionary::from_json_str(r#"{"other":{}}"#).is_err());
    assert!(Dictionary::from_json_str(r#"{"chardefs":{"a":[1]}}"#).is_err());
}

#[test]
fn only_looks_up_one_to_five_ascii_characters() {
    let dictionary = Dictionary::from_json_str(
        r#"{"chardefs":{"a":["one"],"abcde":["five"],"abcdef":["six"]}}"#,
    )
    .expect("valid dictionary should load");

    assert!(dictionary.lookup("").is_none());
    assert_eq!(
        dictionary
            .lookup("A")
            .map(|candidates| candidates[0].as_str()),
        Some("one")
    );
    assert_eq!(
        dictionary
            .lookup("abcde")
            .map(|candidates| candidates[0].as_str()),
        Some("five")
    );
    assert!(dictionary.lookup("abcdef").is_none());
    assert!(dictionary.lookup("注").is_none());
}

#[test]
fn exact_codes_take_priority_over_suffix_candidate_selection() {
    let dictionary = Dictionary::from_json_str(
        r#"{"chardefs":{"a":["first","second","third","fourth","fifth"],"av":["exact-v"],"aw":["exact-w"]}}"#,
    )
    .expect("valid dictionary should load");

    assert_eq!(dictionary.lookup("av").unwrap(), ["exact-v"]);
    assert_eq!(dictionary.lookup("aw").unwrap(), ["exact-w"]);
}

#[test]
fn suffixes_select_one_based_candidate_positions_from_the_base_code() {
    let dictionary = Dictionary::from_json_str(
        r#"{"chardefs":{"a":["first","second","third","fourth","fifth"],"abcd":["one","two","three"]}}"#,
    )
    .expect("valid dictionary should load");

    assert_eq!(dictionary.lookup("av").unwrap(), ["second"]);
    assert_eq!(dictionary.lookup("Ar").unwrap(), ["third"]);
    assert_eq!(dictionary.lookup("as").unwrap(), ["fourth"]);
    assert_eq!(dictionary.lookup("af").unwrap(), ["fifth"]);
    assert_eq!(dictionary.lookup("abcdv").unwrap(), ["two"]);
}

#[test]
fn suffix_fallback_requires_a_supported_suffix_and_an_existing_candidate() {
    let dictionary = Dictionary::from_json_str(
        r#"{"chardefs":{"":["empty-base"],"a":["first","second"],"ab":["only"],"abcd":["one","two","three","four","five"]}}"#,
    )
    .expect("valid dictionary should load");

    assert!(dictionary.lookup("ar").is_none());
    assert!(dictionary.lookup("as").is_none());
    assert!(dictionary.lookup("af").is_none());
    assert!(dictionary.lookup("av").is_some());
    assert!(dictionary.lookup("abx").is_none());
    assert!(dictionary.lookup("abcdev").is_none());
    assert!(dictionary.lookup("abcdef").is_none());
    assert!(dictionary.lookup("v").is_none());
}

#[test]
fn shortest_code_prefers_a_shorter_later_code_and_keeps_the_first_tie() {
    let dictionary =
        Dictionary::from_json_str(r#"{"chardefs":{"aa":["tie","later"],"b":["later","tie"]}}"#)
            .expect("valid dictionary should load");

    assert_eq!(dictionary.shortest_code_for("tie"), Some("aa"));
    assert_eq!(dictionary.shortest_code_for("later"), Some("b"));
}

#[test]
fn shortest_code_appends_the_decimal_candidate_index() {
    let dictionary = Dictionary::from_json_str(r#"{"chardefs":{"ab":["first","second","third"]}}"#)
        .expect("valid dictionary should load");

    assert_eq!(dictionary.shortest_code_for("third"), Some("ab2"));
}

#[test]
fn shortest_code_normalizes_the_dictionary_code_to_lowercase() {
    let dictionary = Dictionary::from_json_str(r#"{"chardefs":{"A":["x"]}}"#)
        .expect("valid dictionary should load");

    assert_eq!(dictionary.shortest_code_for("x"), Some("a"));
}

#[test]
fn shortest_code_returns_none_for_unknown_text() {
    let dictionary = Dictionary::from_json_str(r#"{"chardefs":{"a":["known"]}}"#)
        .expect("valid dictionary should load");

    assert_eq!(dictionary.shortest_code_for("unknown"), None);
}

#[test]
fn merges_custom_candidates_after_base_candidates_and_refreshes_reverse_index() {
    let mut dictionary =
        Dictionary::from_json_str(r#"{"chardefs":{"a":["base-a"],"long":["long-base","shared"]}}"#)
            .expect("valid dictionary should load");

    dictionary
        .merge_custom_json_str(
            r#"{"A":["custom-a","base-a","custom-a"],"b":["custom-b","shared"]}"#,
        )
        .expect("valid custom dictionary should merge");

    assert_eq!(dictionary.lookup("a").unwrap(), ["base-a", "custom-a"]);
    assert_eq!(dictionary.lookup("b").unwrap(), ["custom-b", "shared"]);
    assert_eq!(dictionary.shortest_code_for("custom-a"), Some("a1"));
    assert_eq!(dictionary.shortest_code_for("custom-b"), Some("b"));
    assert_eq!(dictionary.shortest_code_for("shared"), Some("b1"));
    assert_eq!(dictionary.shortest_code_for("base-a"), Some("a"));
}

#[test]
fn merges_case_colliding_custom_codes_in_json_iteration_order() {
    let mut dictionary = Dictionary::from_json_str(r#"{"chardefs":{"a":["base"]}}"#)
        .expect("valid dictionary should load");

    dictionary
        .merge_custom_json_str(
            r#"{"A":["upper-first","shared"],"a":["lower-second","upper-first","last","shared"]}"#,
        )
        .expect("valid custom dictionary should merge");

    assert_eq!(
        dictionary.lookup("a").unwrap(),
        ["base", "upper-first", "shared", "lower-second", "last"]
    );
}

#[test]
fn merge_keeps_the_existing_shortest_code_when_a_custom_code_ties() {
    let mut dictionary =
        Dictionary::from_json_str(r#"{"chardefs":{"aa":["shared"],"b":["other"]}}"#)
            .expect("valid dictionary should load");

    dictionary
        .merge_custom_json_str(r#"{"a":["custom","shared"]}"#)
        .expect("valid custom dictionary should merge");

    assert_eq!(dictionary.shortest_code_for("shared"), Some("aa"));
}

#[test]
fn rejects_invalid_custom_json_without_mutating_the_dictionary() {
    let mut dictionary = Dictionary::from_json_str(r#"{"chardefs":{"a":["base"]}}"#)
        .expect("valid dictionary should load");
    let invalid_sources = [
        r#"{"b":["added"],"zabcdef":["invalid"]}"#,
        r#"{"b":["added"],"z":"not an array"}"#,
        r#"{"b":["added"],"z":["valid",2]}"#,
        r#"{"b":["added"],"注":["invalid"]}"#,
        r#"{"b":["added"],"": ["invalid"]}"#,
        r#"{"b":["added"],"abcdef":["invalid"]}"#,
        r#"{"b":["added"],"#,
        r#"[]"#,
    ];

    for source in invalid_sources {
        assert!(
            dictionary.merge_custom_json_str(source).is_err(),
            "invalid custom dictionary should be rejected: {source}"
        );
        assert_eq!(dictionary.lookup("a").unwrap(), ["base"]);
        assert!(dictionary.lookup("b").is_none());
        assert_eq!(dictionary.shortest_code_for("base"), Some("a"));
        assert_eq!(dictionary.shortest_code_for("added"), None);
    }
}

#[test]
fn loads_local_dictionary_and_keeps_real_candidate_order_when_available() {
    let path = Path::new("docs/liu.json");
    if !path.exists() {
        return;
    }

    let source = fs::read_to_string(path).expect("local dictionary should be readable");
    let original: Value = serde_json::from_str(&source).expect("local dictionary should be JSON");
    let original_entries = original["chardefs"]
        .as_object()
        .expect("chardefs should be an object");
    let dictionary = Dictionary::from_path(path).expect("local dictionary should load");

    assert_eq!(dictionary.len(), original_entries.len());
    let expected = original_entries["a"]
        .as_array()
        .expect("code a should exist");
    let actual = dictionary.lookup("A").expect("code a should be searchable");
    assert_eq!(actual.len(), expected.len());
    assert!(
        actual
            .iter()
            .zip(expected)
            .all(|(actual, expected)| expected.as_str() == Some(actual.as_str()))
    );
    assert!(dictionary.lookup("s.").is_some());
    assert!(dictionary.lookup("v.").is_some());

    let candidate = original_entries["a"][0]
        .as_str()
        .expect("code a should have a string candidate");
    assert_eq!(candidate, "對");
    assert_eq!(dictionary.shortest_code_for(candidate), Some("a"));
}
