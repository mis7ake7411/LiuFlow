use super::*;

#[test]
fn rejects_zero_password_and_read_only_edit_styles() {
    assert!(!is_supported_edit_style(0));
    assert!(!is_supported_edit_style(0x20));
    assert!(!is_supported_edit_style(0x0800));
    assert!(is_supported_edit_style(0x4000_0000));
}

#[test]
fn standard_password_and_read_only_edits_never_fall_back_to_uia() {
    assert_eq!(
        classify_win32_edit_route(Some("Edit"), Some(0x4000_0000)),
        Win32EditRoute::Editable
    );
    assert_eq!(
        classify_win32_edit_route(Some("Edit"), Some(0x20)),
        Win32EditRoute::Ineligible
    );
    assert_eq!(
        classify_win32_edit_route(Some("Edit"), Some(0x0800)),
        Win32EditRoute::Ineligible
    );
    assert_eq!(
        classify_win32_edit_route(Some("RichEdit20W"), Some(0x20)),
        Win32EditRoute::Ineligible
    );
    assert_eq!(
        classify_win32_edit_route(Some("Chrome_RenderWidgetHostHWND"), Some(0)),
        Win32EditRoute::UseUia
    );
}

#[test]
fn scintilla_class_is_exact_and_uses_its_own_win32_route() {
    assert_eq!(
        classify_win32_edit_route(Some("Scintilla"), Some(0)),
        Win32EditRoute::Scintilla
    );
    assert_eq!(
        classify_win32_edit_route(Some("scintilla"), Some(0)),
        Win32EditRoute::UseUia
    );
}

#[test]
fn scintilla_requires_a_successful_read_only_query_to_be_editable() {
    assert_eq!(
        classify_scintilla_read_only(Some(0)),
        Win32EditRoute::Editable
    );
    assert_eq!(
        classify_scintilla_read_only(Some(1)),
        Win32EditRoute::Ineligible
    );
    assert_eq!(
        classify_scintilla_read_only(None),
        Win32EditRoute::Unavailable
    );
}

#[test]
fn focus_process_route_preserves_same_process_and_only_probes_hosted_child_processes() {
    assert_eq!(
        classify_focus_process_route(10, 10, false),
        FocusProcessRoute::SameProcess
    );
    assert_eq!(
        classify_focus_process_route(10, 20, true),
        FocusProcessRoute::UseUia
    );
    assert_eq!(
        classify_focus_process_route(10, 20, false),
        FocusProcessRoute::Unavailable
    );
    assert_eq!(
        classify_focus_process_route(0, 20, true),
        FocusProcessRoute::Unavailable
    );
    assert_eq!(
        classify_focus_process_route(10, 0, true),
        FocusProcessRoute::Unavailable
    );
}

#[test]
fn browser_focus_identity_uses_uia_token_instead_of_shared_hwnd() {
    let first = FocusTarget {
        foreground: 1,
        focus: 2,
        process_id: 3,
        uia_token: Some(super::super::super::browser_focus::test_element_token(10)),
    };
    let same_element = FocusTarget { focus: 99, ..first };
    let other_element = FocusTarget {
        uia_token: Some(super::super::super::browser_focus::test_element_token(11)),
        ..first
    };

    assert_eq!(first, same_element);
    assert_ne!(first, other_element);
}

#[test]
fn ineligible_first_key_blocks_following_key_in_same_uia_element() {
    let target = FocusTarget {
        foreground: 1,
        focus: 2,
        process_id: 3,
        uia_token: Some(super::super::super::browser_focus::test_element_token(10)),
    };
    let mut guard = FocusPassThroughGuard::default();

    guard.block_after_passthrough(FocusObservation::Ineligible(target), 0);

    assert!(guard.must_pass_through(FocusObservation::Editable(target)));
}

#[test]
fn a_different_uia_token_can_retry_with_the_current_first_key() {
    let old = FocusTarget {
        foreground: 1,
        focus: 2,
        process_id: 3,
        uia_token: Some(super::super::super::browser_focus::test_element_token(10)),
    };
    let new = FocusTarget {
        uia_token: Some(super::super::super::browser_focus::test_element_token(11)),
        ..old
    };
    let mut guard = FocusPassThroughGuard::default();
    guard.block_after_passthrough(FocusObservation::Ineligible(old), 0);

    assert!(!guard.must_pass_through(FocusObservation::Editable(new)));
}

#[test]
fn unknown_uia_focus_stays_blocked_for_the_same_foreground_window() {
    let target = FocusTarget {
        foreground: 1,
        focus: 2,
        process_id: 3,
        uia_token: Some(super::super::super::browser_focus::test_element_token(10)),
    };
    let mut guard = FocusPassThroughGuard::default();
    guard.block_after_passthrough(FocusObservation::Timeout { foreground: 1 }, 0);

    assert!(guard.must_pass_through(FocusObservation::Editable(target)));
    assert!(
        !guard.must_pass_through(FocusObservation::Editable(FocusTarget {
            foreground: 4,
            ..target
        }))
    );
}

#[test]
fn unknown_focus_timeout_recovers_only_after_a_newer_event_for_same_foreground() {
    let target = FocusTarget::win32(1, 2, 3);
    let mut guard = FocusPassThroughGuard::default();
    guard.block_after_passthrough(FocusObservation::Timeout { foreground: 1 }, 100);

    assert!(guard.must_pass_through(FocusObservation::Editable(target)));
    assert!(!guard.recover_after_focus_event(4, 101));
    assert!(guard.must_pass_through(FocusObservation::Editable(target)));
    assert!(guard.recover_after_focus_event(1, 101));
    assert!(!guard.must_pass_through(FocusObservation::Editable(target)));
}

#[test]
fn older_equal_and_ambiguous_focus_events_do_not_recover_unknown_focus() {
    let target = FocusTarget::win32(1, 2, 3);
    let mut guard = FocusPassThroughGuard::default();
    guard.block_after_passthrough(FocusObservation::Unavailable { foreground: 1 }, 100);

    for event_time in [99, 100, 100u32.wrapping_add(1 << 31)] {
        assert!(!guard.recover_after_focus_event(1, event_time));
        assert!(guard.must_pass_through(FocusObservation::Editable(target)));
    }
}

#[test]
fn focus_event_after_keyboard_timeout_is_ordered_across_u32_wrap() {
    let target = FocusTarget::win32(1, 2, 3);
    let mut guard = FocusPassThroughGuard::default();
    guard.block_after_passthrough(FocusObservation::Timeout { foreground: 1 }, u32::MAX - 5);

    assert!(guard.recover_after_focus_event(1, 2));
    assert!(!guard.must_pass_through(FocusObservation::Editable(target)));
}

#[test]
fn repeated_unknown_focus_timeout_updates_boundary_without_repeating_warning() {
    let target = FocusTarget::win32(1, 2, 3);
    let mut guard = FocusPassThroughGuard::default();

    assert!(guard.block_after_passthrough(FocusObservation::Timeout { foreground: 1 }, 100,));
    assert!(!guard.block_after_passthrough(FocusObservation::Timeout { foreground: 1 }, 110,));
    assert!(!guard.recover_after_focus_event(1, 105));
    assert!(guard.must_pass_through(FocusObservation::Editable(target)));
    assert!(guard.recover_after_focus_event(1, 111));
}

#[test]
fn focus_switch_without_an_editable_target_blocks_until_foreground_changes() {
    let same_foreground = FocusObservation::NoTarget {
        foreground: Some(4),
    };
    let mut guard = FocusPassThroughGuard::default();

    guard.block_after_passthrough(same_foreground, 0);

    assert!(guard.must_pass_through(same_foreground));
    assert!(guard.must_pass_through(FocusObservation::Timeout { foreground: 4 }));
    assert!(!guard.must_pass_through(FocusObservation::NoTarget {
        foreground: Some(5),
    }));
}

#[test]
fn a_changed_composition_focus_is_not_a_valid_target() {
    let target = FocusTarget {
        foreground: 1,
        focus: 2,
        process_id: 3,
        uia_token: Some(super::super::super::browser_focus::test_element_token(10)),
    };
    let other_dom_element = FocusTarget {
        uia_token: Some(super::super::super::browser_focus::test_element_token(11)),
        ..target
    };

    assert!(focus_observation_matches(
        FocusObservation::Editable(target),
        Some(target)
    ));
    assert!(!focus_observation_matches(
        FocusObservation::Editable(other_dom_element),
        Some(target)
    ));
    assert!(!focus_observation_matches(
        FocusObservation::Timeout { foreground: 1 },
        Some(target)
    ));
}
