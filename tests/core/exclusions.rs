use liuflow::core::exclusions::{ExclusionReason, ExclusionRules};

#[test]
fn empty_settings_allow_all_previous_process_and_title_patterns() {
    let rules = ExclusionRules::new(&[], &[]);
    assert!(rules.is_empty());

    for path in [
        r"C:\Windows\System32\MSTSC.EXE",
        r"C:\Games\Cyberpunk2077.exe",
        r"C:\Tools\vncviewer.exe",
    ] {
        assert_eq!(
            rules.exclusion_reason(path, "ordinary window"),
            None,
            "path: {path}"
        );
    }
    assert_eq!(
        rules.exclusion_reason(r"C:\Apps\browser.exe", "Support - Chrome 遠端桌面"),
        None
    );
}

#[test]
fn explicitly_configured_process_patterns_match_case_insensitive_path_substrings() {
    let patterns = vec![
        "mstsc.exe".to_owned(),
        "cyberpunk2077.exe".to_owned(),
        "vncviewer.exe".to_owned(),
        "mstsc.exe".to_owned(),
    ];
    let rules = ExclusionRules::new(&patterns, &[]);
    assert!(!rules.is_empty());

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
fn user_process_patterns_are_trimmed_unquoted_lowercased_and_deduplicated() {
    let patterns = vec![
        r#"  "C:\Games\測試.exe"  "#.to_owned(),
        r#"c:\games\測試.exe"#.to_owned(),
    ];
    let rules = ExclusionRules::new(&patterns, &[]);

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
fn empty_and_quote_only_process_or_title_patterns_never_match_everything() {
    let process_patterns = vec![String::new(), "   ".to_owned(), "\"\"".to_owned()];
    let title_patterns = vec![String::new(), "   ".to_owned(), "\"\"".to_owned()];
    let rules = ExclusionRules::new(&process_patterns, &title_patterns);
    assert!(rules.is_empty());

    assert_eq!(
        rules.exclusion_reason(r"C:\Apps\ordinary.exe", "ordinary window"),
        None
    );
}

#[test]
fn glob_characters_are_literal_in_process_and_title_patterns() {
    let process_patterns = vec![r"C:\Apps\*.exe".to_owned()];
    let title_patterns = vec!["Support * Chrome".to_owned()];
    let rules = ExclusionRules::new(&process_patterns, &title_patterns);

    assert_eq!(
        rules.exclusion_reason(r"C:\Apps\editor.exe", "Support with Chrome"),
        None
    );
    assert_eq!(
        rules.exclusion_reason(r"C:\Apps\*.exe", "ordinary window"),
        Some(ExclusionReason::Process)
    );
    assert_eq!(
        rules.exclusion_reason(r"C:\Apps\editor.exe", "Support * Chrome"),
        Some(ExclusionReason::WindowTitle)
    );
}

#[test]
fn explicitly_configured_title_patterns_match_case_insensitively() {
    let patterns = vec![
        r#"  "Support - Chrome 遠端桌面"  "#.to_owned(),
        "support - chrome 遠端桌面".to_owned(),
    ];
    let rules = ExclusionRules::new(&[], &patterns);
    assert!(!rules.is_empty());

    assert_eq!(
        rules.exclusion_reason(
            r"C:\Apps\browser.exe",
            "Current session: SUPPORT - CHROME 遠端桌面"
        ),
        Some(ExclusionReason::WindowTitle)
    );
    assert_eq!(
        rules.exclusion_reason(r"C:\Apps\browser.exe", "ordinary browser"),
        None
    );
}

#[test]
fn process_match_takes_precedence_over_an_explicit_title_match() {
    let process_patterns = vec!["client.exe".to_owned()];
    let title_patterns = vec!["remote support".to_owned()];
    let rules = ExclusionRules::new(&process_patterns, &title_patterns);

    assert_eq!(
        rules.exclusion_reason(r"C:\Apps\client.exe", "remote support"),
        Some(ExclusionReason::Process)
    );
}
