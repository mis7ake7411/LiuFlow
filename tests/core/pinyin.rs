use std::{fs, path::Path};

use liuflow::core::pinyin::{PinyinDictionary, PinyinDictionaryError};

const HEADER: &str = "VERSION_0.01\na b c d e\nㄅ ㄆ ㄇ ㄈ ㄉ\n";

#[test]
fn parses_crlf_and_preserves_candidate_file_order() {
    let source = format!("{HEADER}ab first second third\n").replace('\n', "\r\n");
    let dictionary = PinyinDictionary::from_text(&source).expect("valid dictionary should load");

    assert_eq!(
        dictionary.lookup("ab"),
        Some(["first".to_owned(), "second".to_owned(), "third".to_owned()].as_slice())
    );
}

#[test]
fn displays_key_codes_using_the_original_zhuyin_header() {
    let source = format!("{HEADER}ab 甲\n");
    let dictionary = PinyinDictionary::from_text(&source).expect("valid dictionary should load");

    assert_eq!(dictionary.display_code("ab"), "ㄅㄆ");
    assert_eq!(dictionary.display_code("AB"), "ㄅㄆ");
    assert_eq!(dictionary.display_code("a?b"), "ㄅ?ㄆ");
}

#[test]
fn reverse_lookup_maps_candidates_to_unique_pronunciations_in_source_order() {
    let source = format!("{HEADER}a 甲 乙\nb 丙 甲\na 丁 甲\n");
    let dictionary = PinyinDictionary::from_text(&source).expect("valid dictionary should load");

    assert_eq!(
        dictionary.pronunciations_for("甲"),
        Some(["ㄅ".to_owned(), "ㄆ".to_owned()].as_slice())
    );
}

#[test]
fn same_sound_sorts_rows_by_query_position_stably_and_deduplicates_candidates() {
    let source = format!("{HEADER}a 甲 乙 丙\nb 丁 戊 甲 己\nc 庚 甲 辛\nd 壬 甲 癸\n");
    let dictionary = PinyinDictionary::from_text(&source).expect("valid dictionary should load");

    assert_eq!(
        dictionary.same_sound_candidates("甲"),
        ["甲", "乙", "丙", "庚", "辛", "壬", "癸", "丁", "戊", "己"]
    );
}

#[test]
fn duplicate_codes_are_last_wins_for_lookup_but_all_rows_feed_same_sound() {
    let source = format!("{HEADER}a 甲 乙\na 丙 甲\n");
    let dictionary = PinyinDictionary::from_text(&source).expect("valid dictionary should load");

    assert_eq!(
        dictionary.lookup("a"),
        Some(["丙".to_owned(), "甲".to_owned()].as_slice())
    );
    assert_eq!(dictionary.same_sound_candidates("甲"), ["甲", "乙", "丙"]);
}

#[test]
fn rejects_unsupported_versions_mismatched_headers_and_unknown_code_keys() {
    assert!(matches!(
        PinyinDictionary::from_text("VERSION_0.02\na b\nㄅ ㄆ\na 甲\n"),
        Err(PinyinDictionaryError::UnsupportedVersion(_))
    ));
    assert!(matches!(
        PinyinDictionary::from_text("VERSION_0.01\na b\nㄅ\na 甲\n"),
        Err(PinyinDictionaryError::HeaderLengthMismatch { .. })
    ));
    assert!(matches!(
        PinyinDictionary::from_text("VERSION_0.01\na aa\nㄅ ㄆ\na 甲\n"),
        Err(PinyinDictionaryError::InvalidHeaderKey(_))
    ));
    assert!(matches!(
        PinyinDictionary::from_text("VERSION_0.01\na a\nㄅ ㄆ\na 甲\n"),
        Err(PinyinDictionaryError::DuplicateHeaderKey('a'))
    ));
    assert!(matches!(
        PinyinDictionary::from_text("VERSION_0.01\na\nㄅ\nb 甲\n"),
        Err(PinyinDictionaryError::InvalidEntry { .. })
    ));
    assert!(matches!(
        PinyinDictionary::from_text("VERSION_0.01\na\nㄅ\na\n"),
        Err(PinyinDictionaryError::InvalidEntry {
            reason: liuflow::core::pinyin::PinyinEntryError::MissingCandidates,
            ..
        })
    ));
}

#[test]
fn loads_local_pinyi_file_when_available() {
    let path = Path::new("docs/pinyi.txt");
    if !path.exists() {
        return;
    }

    let source = fs::read_to_string(path).expect("local pinyi file should be readable as UTF-8");
    let dictionary =
        PinyinDictionary::from_text(&source).expect("local pinyi file should be well-formed");

    assert_eq!(dictionary.lookup("-3").unwrap()[0], "爾");
    assert!(
        dictionary
            .pronunciations_for("爾")
            .unwrap()
            .contains(&"ㄦˇ".to_owned())
    );
    assert!(dictionary.same_sound_candidates("爾").contains(&"耳"));
    assert_eq!(dictionary.lookup("2jo4").unwrap()[0], "對");
    assert!(
        dictionary
            .pronunciations_for("對")
            .unwrap()
            .contains(&"ㄉㄨㄟˋ".to_owned())
    );
    assert_eq!(dictionary.lookup("zo6").unwrap()[0], "肥");
    assert!(
        dictionary
            .pronunciations_for("肥")
            .unwrap()
            .contains(&"ㄈㄟˊ".to_owned())
    );
}
