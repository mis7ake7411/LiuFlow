use super::*;

#[test]
fn diagnostic_focus_metadata_uses_target_process_ids_instead_of_window_handles() {
    let target = FocusTarget::win32(0x1100, 0x2200, 37);
    let observation = FocusObservation::Editable(target);

    let process_ids = super::diagnostic_process_ids_with(
        observation,
        |window| match window {
            0x1100 => Some(37),
            0x2200 => Some(41),
            _ => None,
        },
        |_| (None, None),
    );

    assert_eq!(process_ids, (Some(37), Some(41)));
    assert_ne!(process_ids, (Some(0x1100), Some(0x2200)));
}

#[test]
fn diagnostic_unknown_focus_metadata_keeps_only_the_observed_foreground_pid() {
    let observation = FocusObservation::Timeout { foreground: 0x3300 };

    let process_ids = super::diagnostic_process_ids_with(
        observation,
        |_| None,
        |window| {
            assert_eq!(window, 0x3300);
            (Some(43), Some(47))
        },
    );

    assert_eq!(process_ids, (Some(43), Some(47)));
}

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
fn registered_candidate_is_editable_only_for_its_own_editor_focus() {
    let owner = 10 as HWND;
    let candidate = 11 as HWND;
    let process_id = 7;
    let expected = FocusObservation::Editable(FocusTarget::win32(owner, candidate, process_id));

    assert_eq!(
        classify_registered_editor_focus(
            owner,
            candidate,
            process_id,
            process_id,
            Some((owner, candidate)),
            true,
            Some("Edit"),
            Some(0x4000_0000),
            Some(true),
        ),
        Some(expected)
    );
}

#[test]
fn registered_editor_keeps_every_non_candidate_control_ineligible() {
    let owner = 10 as HWND;
    let candidate = 11 as HWND;
    let sibling_edit = 12 as HWND;
    let code_edit = 13 as HWND;
    let list = 14 as HWND;
    let button = 15 as HWND;
    let outside = 16 as HWND;
    let process_id = 7;
    let pair = Some((owner, candidate));

    for focused in [owner, sibling_edit, code_edit, list, button] {
        assert_eq!(
            classify_registered_editor_focus(
                owner, focused, process_id, process_id, pair, true, None, None, None,
            ),
            Some(FocusObservation::Ineligible(FocusTarget::win32(
                owner, focused, process_id
            )))
        );
    }

    assert_eq!(
        classify_registered_editor_focus(
            owner, outside, process_id, process_id, pair, false, None, None, None,
        ),
        Some(FocusObservation::NoTarget {
            foreground: Some(owner)
        })
    );
    assert_eq!(
        classify_registered_editor_focus(
            owner,
            candidate,
            process_id,
            process_id + 1,
            pair,
            true,
            Some("Edit"),
            Some(0x4000_0000),
            Some(true),
        ),
        Some(FocusObservation::NoTarget {
            foreground: Some(owner)
        })
    );
    assert_eq!(
        classify_registered_editor_focus(
            owner,
            candidate,
            process_id,
            process_id,
            None,
            true,
            Some("Edit"),
            Some(1),
            Some(true),
        ),
        None
    );
    assert_eq!(
        classify_registered_editor_focus(
            owner + 1,
            candidate,
            process_id,
            process_id,
            pair,
            true,
            Some("Edit"),
            Some(0x4000_0000),
            Some(true),
        ),
        None
    );
}

#[test]
fn registered_candidate_rejects_password_read_only_disabled_and_unknown_state() {
    let owner = 10 as HWND;
    let candidate = 11 as HWND;
    let process_id = 7;
    let pair = Some((owner, candidate));

    for (style, enabled) in [
        (Some(0x20), Some(true)),
        (Some(0x0800), Some(true)),
        (Some(0x4000_0000), Some(false)),
    ] {
        assert_eq!(
            classify_registered_editor_focus(
                owner,
                candidate,
                process_id,
                process_id,
                pair,
                true,
                Some("Edit"),
                style,
                enabled,
            ),
            Some(FocusObservation::Ineligible(FocusTarget::win32(
                owner, candidate, process_id
            )))
        );
    }

    assert_eq!(
        classify_registered_editor_focus(
            owner, candidate, process_id, process_id, pair, true, None, None, None,
        ),
        Some(FocusObservation::Unavailable { foreground: owner })
    );
}

#[test]
fn own_editor_focus_guard_unblocks_only_for_the_registered_candidate() {
    let owner = 10 as HWND;
    let candidate = 11 as HWND;
    let code_edit = 12 as HWND;
    let process_id = 7;
    let pair = Some((owner, candidate));
    let observe = |focused, class_name, style, enabled| {
        classify_registered_editor_focus(
            owner, focused, process_id, process_id, pair, true, class_name, style, enabled,
        )
        .expect("current registered editor focus")
    };
    let code = observe(code_edit, None, None, None);
    let candidate_edit = observe(candidate, Some("Edit"), Some(0x4000_0000), Some(true));
    let read_only_candidate = observe(candidate, Some("Edit"), Some(0x0800), Some(true));
    let mut guard = FocusPassThroughGuard::default();

    assert!(matches!(code, FocusObservation::Ineligible(_)));
    guard.block_after_passthrough(code, 100);
    assert!(guard.must_pass_through(code));
    assert!(!guard.must_pass_through(candidate_edit));

    guard.block_after_passthrough(code, 101);
    assert!(guard.must_pass_through(code));
    guard.block_after_passthrough(read_only_candidate, 102);
    assert!(guard.must_pass_through(read_only_candidate));
}

#[test]
fn browser_focus_identity_uses_uia_token_instead_of_shared_hwnd() {
    let first = FocusTarget::uia(
        1,
        2,
        3,
        super::super::super::browser_focus::test_element_token(10),
    );
    let same_element = FocusTarget { focus: 99, ..first };
    let other_element = FocusTarget::uia(
        1,
        2,
        3,
        super::super::super::browser_focus::test_element_token(11),
    );

    assert_eq!(first, same_element);
    assert_ne!(first, other_element);
}

#[test]
fn ineligible_first_key_blocks_following_key_in_same_uia_element() {
    let target = FocusTarget::uia(
        1,
        2,
        3,
        super::super::super::browser_focus::test_element_token(10),
    );
    let mut guard = FocusPassThroughGuard::default();

    guard.block_after_passthrough(FocusObservation::Ineligible(target), 0);

    assert!(guard.must_pass_through(FocusObservation::Editable(target)));
}

#[test]
fn a_different_uia_token_can_retry_with_the_current_first_key() {
    let old = FocusTarget::uia(
        1,
        2,
        3,
        super::super::super::browser_focus::test_element_token(10),
    );
    let new = FocusTarget::uia(
        1,
        2,
        3,
        super::super::super::browser_focus::test_element_token(11),
    );
    let mut guard = FocusPassThroughGuard::default();
    guard.block_after_passthrough(FocusObservation::Ineligible(old), 0);

    assert!(!guard.must_pass_through(FocusObservation::Editable(new)));
}

#[test]
fn unknown_uia_focus_stays_blocked_for_the_same_foreground_window() {
    let target = FocusTarget::uia(
        1,
        2,
        3,
        super::super::super::browser_focus::test_element_token(10),
    );
    let mut guard = FocusPassThroughGuard::default();
    guard.block_after_passthrough(FocusObservation::Timeout { foreground: 1 }, 0);

    assert!(guard.must_pass_through(FocusObservation::Editable(target)));
    assert!(
        !guard.must_pass_through(FocusObservation::Editable(FocusTarget::uia(
            4,
            2,
            3,
            super::super::super::browser_focus::test_element_token(10),
        )))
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
    let target = FocusTarget::uia(
        1,
        2,
        3,
        super::super::super::browser_focus::test_element_token(10),
    );
    let other_dom_element = FocusTarget::uia(
        1,
        2,
        3,
        super::super::super::browser_focus::test_element_token(11),
    );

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

#[test]
fn compatibility_focus_identity_includes_route_and_activity_epoch() {
    let target = FocusTarget::compatibility(1, 2, 3, 7);

    assert_eq!(target.compatibility_epoch(), Some(7));
    assert_eq!(target, FocusTarget::compatibility(1, 2, 3, 7));
    assert_ne!(target, FocusTarget::compatibility(1, 2, 3, 8));
    assert_ne!(target, FocusTarget::win32(1, 2, 3));
    assert_ne!(
        target,
        FocusTarget::uia(
            1,
            2,
            3,
            super::super::super::browser_focus::test_element_token(7),
        )
    );
}

#[test]
fn compatibility_accepts_enabled_unknown_native_focus_and_rejects_protected_fields() {
    assert_eq!(
        classify_compatibility_native_route(
            10,
            10,
            true,
            Some("VendorCanvas"),
            Some(0),
            Some(true)
        ),
        Win32EditRoute::Editable
    );
    assert_eq!(
        classify_compatibility_native_route(10, 10, true, Some("Edit"), Some(0x20), Some(true)),
        Win32EditRoute::Ineligible
    );
    assert_eq!(
        classify_compatibility_native_route(
            10,
            10,
            true,
            Some("RichEdit20W"),
            Some(0x0800),
            Some(true),
        ),
        Win32EditRoute::Ineligible
    );
    assert_eq!(
        classify_compatibility_native_route(10, 10, true, Some("Scintilla"), Some(0), Some(false)),
        Win32EditRoute::Ineligible
    );
    assert_eq!(
        classify_compatibility_native_route(
            10,
            10,
            true,
            Some("VendorCanvas"),
            Some(0),
            Some(false)
        ),
        Win32EditRoute::Ineligible
    );
    assert_eq!(
        classify_compatibility_native_route(10, 10, true, Some("VendorCanvas"), Some(0), None),
        Win32EditRoute::Unavailable
    );
}

#[test]
fn compatibility_route_accepts_a_foreground_child_from_another_process() {
    assert_eq!(
        classify_compatibility_native_route(
            10,
            20,
            true,
            Some("HostedCanvas"),
            Some(0),
            Some(true),
        ),
        Win32EditRoute::Editable
    );
}

#[test]
fn compatibility_route_rejects_an_unrelated_foreign_process_focus() {
    assert_eq!(
        classify_compatibility_native_route(
            10,
            20,
            false,
            Some("UnrelatedWindow"),
            Some(0),
            Some(true),
        ),
        Win32EditRoute::Unavailable
    );
}

#[test]
fn compatibility_route_rejects_manual_targets_while_any_mouse_button_is_down() {
    assert!(all_mouse_buttons_released_with(|_| false));
    for pressed in MOUSE_BUTTONS {
        assert!(!all_mouse_buttons_released_with(|button| button == pressed));
    }
}
