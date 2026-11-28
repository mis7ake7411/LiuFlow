use liuflow::core::custom_dictionary::{
    AddOutcome, CustomDictionary, CustomDictionaryError, MoveOutcome, RemoveOutcome, ReplaceOutcome,
};

#[test]
fn parses_current_custom_json_rules_and_normalizes_duplicate_codes() {
    let dictionary = CustomDictionary::parse(r#"{"A":["first",""],"a":["second","first"]}"#)
        .expect("valid custom dictionary should load");

    assert_eq!(
        dictionary
            .iter()
            .map(|(code, candidates)| (code.to_owned(), candidates.to_vec()))
            .collect::<Vec<_>>(),
        vec![(
            "a".to_owned(),
            ["first", "", "second"].map(str::to_owned).to_vec()
        )]
    );
    assert_eq!(
        dictionary.rows().collect::<Vec<_>>(),
        vec![("a", 0, "first"), ("a", 1, ""), ("a", 2, "second"),]
    );

    let encoded = dictionary
        .to_pretty_json()
        .expect("custom dictionary should serialize");
    assert_eq!(
        CustomDictionary::parse(&encoded)
            .expect("serialized data should parse")
            .rows()
            .collect::<Vec<_>>(),
        dictionary.rows().collect::<Vec<_>>()
    );
}

#[test]
fn rejects_invalid_json_schema_and_codes_without_partial_parse() {
    for source in [
        "not json",
        "[]",
        r#"{"a":"candidate"}"#,
        r#"{"a":[1]}"#,
        r#"{"":[]}"#,
        r#"{"abcdef":[]}"#,
        r#"{"詞":[]}"#,
    ] {
        assert!(
            CustomDictionary::parse(source).is_err(),
            "source should be rejected: {source}"
        );
    }
}

#[test]
fn add_normalizes_code_preserves_order_and_reports_duplicates() {
    let mut dictionary =
        CustomDictionary::parse(r#"{"a":["first"]}"#).expect("valid custom dictionary should load");

    assert_eq!(dictionary.add("AB", "second"), Ok(AddOutcome::Added));
    assert_eq!(dictionary.add("ab", "third"), Ok(AddOutcome::Added));
    assert_eq!(dictionary.add("AB", "second"), Ok(AddOutcome::Duplicate));
    assert_eq!(
        dictionary.iter().collect::<Vec<_>>(),
        vec![
            ("a", ["first"].map(str::to_owned).as_slice()),
            ("ab", ["second", "third"].map(str::to_owned).as_slice()),
        ]
    );
}

#[test]
fn replace_matches_ucl_append_order_and_keeps_data_when_target_is_duplicate() {
    let mut dictionary =
        CustomDictionary::parse(r#"{"a":["first","second","existing"],"b":["target"]}"#)
            .expect("valid custom dictionary should load");

    assert_eq!(
        dictionary.replace("A", 0, "a", "edited"),
        Ok(ReplaceOutcome::Replaced)
    );
    assert_eq!(
        dictionary
            .iter()
            .find(|(code, _)| *code == "a")
            .unwrap()
            .1
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["second", "existing", "edited"]
    );
    assert_eq!(
        dictionary.replace("a", 0, "b", "moved"),
        Ok(ReplaceOutcome::Replaced)
    );
    assert_eq!(
        dictionary
            .iter()
            .find(|(code, _)| *code == "b")
            .unwrap()
            .1
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["target", "moved"]
    );

    let before = dictionary.to_pretty_json().unwrap();
    assert_eq!(
        dictionary.replace("a", 0, "b", "target"),
        Ok(ReplaceOutcome::Duplicate)
    );
    assert_eq!(dictionary.to_pretty_json().unwrap(), before);
}

#[test]
fn invalid_replacement_is_atomic_and_empty_candidates_are_rejected_for_edits() {
    let mut dictionary =
        CustomDictionary::parse(r#"{"a":["first"]}"#).expect("valid custom dictionary should load");
    let before = dictionary.to_pretty_json().unwrap();

    assert_eq!(
        dictionary.replace("a", 0, "abcdef", "edited"),
        Err(CustomDictionaryError::InvalidCode)
    );
    assert_eq!(
        dictionary.replace("a", 0, "b", ""),
        Err(CustomDictionaryError::EmptyCandidate)
    );
    assert_eq!(
        dictionary.replace("a", 1, "b", "edited"),
        Err(CustomDictionaryError::ItemNotFound)
    );
    assert_eq!(dictionary.to_pretty_json().unwrap(), before);

    assert_eq!(
        dictionary.add("a", ""),
        Err(CustomDictionaryError::EmptyCandidate)
    );
}

#[test]
fn remove_and_move_operations_report_boundary_and_remove_empty_codes() {
    let mut dictionary = CustomDictionary::parse(r#"{"a":["first","second"]}"#)
        .expect("valid custom dictionary should load");

    assert_eq!(dictionary.move_up("a", 0), Ok(MoveOutcome::AtBoundary));
    assert_eq!(dictionary.move_down("a", 1), Ok(MoveOutcome::AtBoundary));
    assert_eq!(dictionary.move_up("a", 1), Ok(MoveOutcome::Moved));
    assert_eq!(
        dictionary
            .iter()
            .next()
            .unwrap()
            .1
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["second", "first"]
    );
    assert_eq!(dictionary.remove("a", 0), Ok(RemoveOutcome::Removed));
    assert_eq!(dictionary.remove("a", 0), Ok(RemoveOutcome::Removed));
    assert!(dictionary.is_empty());
    assert_eq!(
        dictionary
            .iter()
            .map(|(code, candidates)| (code, candidates.is_empty()))
            .collect::<Vec<_>>(),
        vec![("a", true)]
    );
    assert_eq!(dictionary.remove("a", 0), Ok(RemoveOutcome::NotFound));
}
