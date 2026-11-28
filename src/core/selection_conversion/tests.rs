use super::{codes_to_text, text_to_codes};
use crate::core::dictionary::Dictionary;

fn dictionary(source: &str) -> Dictionary {
    Dictionary::from_json_str(source).expect("synthetic dictionary should load")
}

#[test]
fn codes_to_text_resolves_numeric_aliases_suffix_fallback_and_exact_codes() {
    let dictionary = dictionary(
        r#"{"chardefs":{"a":["first","second","third","fourth","fifth","sixth"],"av":["exact-v"],"aw":["exact-w"],"c":["c0","c1","c2","c3","c4","c5"],"longbase":["long-zero","long-one"],"longcode":["long-code"]}}"#,
    );

    assert_eq!(
        codes_to_text(
            &dictionary,
            "a1 ar as af cv cr cs cf cw av aw longbase1 longcode"
        ),
        "secondthirdfourthfifthc1c2c3c4c5exact-vexact-wlong-onelong-code"
    );
}

#[test]
fn codes_to_text_trims_python_whitespace_and_preserves_line_structure() {
    let dictionary = dictionary(r#"{"chardefs":{"a":["first","second"],"p":["prefix"]}}"#);

    assert_eq!(
        codes_to_text(&dictionary, "\u{001c}A1  A \r\n \r\n{X}\u{001f}"),
        "secondfirst\n\n{x}"
    );
    assert_eq!(codes_to_text(&dictionary, "P \tA1"), "prefixsecond");
    assert_eq!(
        codes_to_text(&dictionary, "P \tMiXeD\t next"),
        "prefix\tmixed\tnext"
    );
}

#[test]
fn codes_to_text_keeps_historical_aliases_and_does_not_decode_unindexed_numbers() {
    let dictionary = dictionary(
        r#"{"chardefs":{"a":["other","alias-target"],"a1":["other"],"aa":["one","shared"],"b":["shared"],"d":["first","duplicate","duplicate"],"m":["zero","one","two","three","four","five","six","seven","eight","nine","ten"]}}"#,
    );

    assert_eq!(
        codes_to_text(&dictionary, "a1 aa1 d2 m10"),
        "alias-targetsharedd2ten"
    );
}

#[test]
fn codes_to_text_uses_aliases_added_by_custom_merges_and_ignores_duplicates() {
    let mut dictionary = dictionary(r#"{"chardefs":{"longcode":["shared"]}}"#);
    dictionary
        .merge_custom_json_str(r#"{"a":["shared","extra","extra"]}"#)
        .expect("synthetic custom dictionary should merge");

    assert_eq!(
        codes_to_text(&dictionary, "longcode a a1 a2"),
        "sharedsharedextraa2"
    );
}

#[test]
fn codes_to_text_lowercases_unknown_tokens_without_interpreting_braces() {
    let dictionary = dictionary(r#"{"chardefs":{"a":["known"]}}"#);

    assert_eq!(
        codes_to_text(&dictionary, "MiXeD {Send} aBC"),
        "mixed{send}abc"
    );
}

#[test]
fn codes_to_text_skips_tokens_that_trim_to_empty() {
    let dictionary = dictionary(r#"{"chardefs":{"a":["first","second"]}}"#);

    assert_eq!(codes_to_text(&dictionary, "a \t a1"), "firstsecond");
}

#[test]
fn selected_code_lookup_keeps_ordinary_lookup_limits() {
    let dictionary = dictionary(
        r#"{"chardefs":{"a":["a0","a1","a2","a3","a4","a5"],"longbase":["long-zero","long-one"]}}"#,
    );

    assert_eq!(codes_to_text(&dictionary, "a a1 longbase1"), "a0a1long-one");
    assert!(dictionary.lookup("aw").is_none());
    assert!(dictionary.lookup("longbase1").is_none());
}

#[test]
fn text_to_codes_traditionalizes_then_maps_each_scalar_independently() {
    let dictionary = dictionary(
        r#"{"chardefs":{"a":["皇","皇后"],"b":["后"],"c":["first","second","頭"],"d":["髮"],"e":["髮"],"z":["皇后"]}}"#,
    );

    assert_eq!(text_to_codes(&dictionary, "皇后头发"), "a b c2 d");
}

#[test]
fn text_to_codes_preserves_unknown_scalars_cr_removal_and_newline_edges() {
    let dictionary = dictionary(r#"{"chardefs":{"a":["對"]}}"#);

    assert_eq!(text_to_codes(&dictionary, "对\r\n\nX🧋\r"), "a\n\nX 🧋");
    assert_eq!(text_to_codes(&dictionary, "对\n"), "a\n");
    assert_eq!(text_to_codes(&dictionary, "对 对"), "a   a");
    assert_eq!(text_to_codes(&dictionary, ""), "");
}

#[test]
fn text_to_codes_uses_reverse_indexes_updated_by_custom_merges() {
    let mut dictionary = dictionary(r#"{"chardefs":{"longcode":["對"]}}"#);
    dictionary
        .merge_custom_json_str(r#"{"a":["對"]}"#)
        .expect("synthetic custom dictionary should merge");

    assert_eq!(text_to_codes(&dictionary, "对"), "a");
}
