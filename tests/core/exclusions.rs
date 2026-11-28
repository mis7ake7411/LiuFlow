use liuflow::core::exclusions::{ExclusionReason, ExclusionRules};

#[test]
fn built_in_process_patterns_match_case_insensitive_path_substrings() {
    let rules = ExclusionRules::new(&[]);

    for path in [
        r"C:\Windows\System32\MSTSC.EXE",
        r"C:\Games\Cyberpunk2077.exe",
        r"C:\Tools\vncviewer.exe",
        r"C:\wrapper\mstsc.exe.backup\launcher.exe",
    ] {
        assert_eq!(
            rules.exclusion_reason(path, "ordinary window"),
            Some(ExclusionReason::Process),
            "path: {path}"
        );
    }
}

#[test]
fn user_patterns_are_trimmed_unquoted_lowercased_and_deduplicated() {
    let patterns = vec![
        r#"  "C:\Games\測試.exe"  "#.to_owned(),
        r#"c:\games\測試.exe"#.to_owned(),
    ];
    let rules = ExclusionRules::new(&patterns);

    assert_eq!(
        rules.exclusion_reason(r"D:\Apps\C:\Games\測試.exe\child.dll", ""),
        Some(ExclusionReason::Process)
    );
    assert_eq!(
        rules.exclusion_reason(r"D:\Apps\game.exe", ""),
        None,
        "user patterns are literal path substrings, not globs"
    );
}

#[test]
fn empty_and_quote_only_user_patterns_never_match_every_process() {
    let patterns = vec![String::new(), "   ".to_owned(), "\"\"".to_owned()];
    let rules = ExclusionRules::new(&patterns);

    assert_eq!(rules.exclusion_reason(r"C:\Apps\ordinary.exe", ""), None);
}

#[test]
fn glob_characters_are_literal_in_user_patterns() {
    let patterns = vec![r"C:\Apps\*.exe".to_owned()];
    let rules = ExclusionRules::new(&patterns);

    assert_eq!(rules.exclusion_reason(r"C:\Apps\editor.exe", ""), None);
    assert_eq!(
        rules.exclusion_reason(r"C:\Apps\*.exe", ""),
        Some(ExclusionReason::Process)
    );
}

#[test]
fn remote_desktop_title_is_matched_case_insensitively() {
    let rules = ExclusionRules::new(&[]);

    assert_eq!(
        rules.exclusion_reason(r"C:\Apps\browser.exe", "Support - Chrome 遠端桌面"),
        Some(ExclusionReason::RemoteDesktopTitle)
    );
    assert_eq!(
        rules.exclusion_reason(r"C:\Apps\browser.exe", "ordinary browser"),
        None
    );
}

#[test]
fn process_match_takes_precedence_over_remote_desktop_title() {
    let rules = ExclusionRules::new(&[]);

    assert_eq!(
        rules.exclusion_reason(r"C:\Apps\mstsc.exe", "- Chrome 遠端桌面"),
        Some(ExclusionReason::Process)
    );
}
