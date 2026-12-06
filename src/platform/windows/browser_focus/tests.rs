use super::{
    EditClassification, EditProperties, ElementToken, ExchangeError, TokenRegistry,
    classify_edit_properties, classify_edit_properties_with_text_pattern, exchange,
};
use std::sync::mpsc::{self, SyncSender};
use std::time::{Duration, Instant};
use windows::Win32::UI::Accessibility::{
    UIA_ButtonControlTypeId, UIA_ComboBoxControlTypeId, UIA_CustomControlTypeId,
    UIA_DocumentControlTypeId, UIA_EditControlTypeId, UIA_PaneControlTypeId, UIA_TextControlTypeId,
    UIA_WindowControlTypeId,
};

fn editable_properties() -> EditProperties {
    editable_properties_for(UIA_EditControlTypeId.0 as i32)
}

fn editable_properties_for(control_type: i32) -> EditProperties {
    EditProperties {
        control_type: Some(control_type),
        has_keyboard_focus: Some(true),
        is_enabled: Some(true),
        is_password: Some(false),
        value_is_read_only: Some(false),
        text_pattern_is_read_only: Some(false),
    }
}

#[test]
fn accepts_only_focused_enabled_non_password_writable_edit_or_combo_box() {
    for control_type in [
        UIA_EditControlTypeId.0 as i32,
        UIA_ComboBoxControlTypeId.0 as i32,
    ] {
        let properties = editable_properties_for(control_type);
        assert_eq!(
            classify_edit_properties(properties),
            EditClassification::Editable
        );

        for properties in [
            EditProperties {
                has_keyboard_focus: Some(false),
                ..properties
            },
            EditProperties {
                is_enabled: Some(false),
                ..properties
            },
            EditProperties {
                is_password: Some(true),
                ..properties
            },
            EditProperties {
                value_is_read_only: Some(true),
                ..properties
            },
        ] {
            assert_eq!(
                classify_edit_properties(properties),
                EditClassification::Ineligible
            );
        }
    }

    assert_eq!(
        classify_edit_properties(editable_properties_for(50000)),
        EditClassification::Ineligible
    );
}

#[test]
fn missing_required_property_fails_closed_as_unavailable() {
    for properties in [
        EditProperties {
            control_type: None,
            ..editable_properties()
        },
        EditProperties {
            has_keyboard_focus: None,
            ..editable_properties()
        },
        EditProperties {
            is_enabled: None,
            ..editable_properties()
        },
        EditProperties {
            is_password: None,
            ..editable_properties()
        },
        EditProperties {
            value_is_read_only: None,
            ..editable_properties()
        },
    ] {
        assert_eq!(
            classify_edit_properties(properties),
            EditClassification::Unavailable
        );
    }
}

#[test]
fn explicit_protected_properties_reject_even_when_other_properties_are_missing() {
    for properties in [
        EditProperties {
            is_password: Some(true),
            value_is_read_only: None,
            ..editable_properties()
        },
        EditProperties {
            is_enabled: Some(false),
            is_password: None,
            ..editable_properties()
        },
        EditProperties {
            has_keyboard_focus: Some(false),
            value_is_read_only: None,
            ..editable_properties()
        },
        EditProperties {
            value_is_read_only: Some(true),
            is_enabled: None,
            ..editable_properties()
        },
    ] {
        assert_eq!(
            classify_edit_properties(properties),
            EditClassification::Ineligible
        );
    }
}

#[test]
fn known_noneditable_uia_controls_reject_even_when_edit_properties_are_missing() {
    assert_eq!(
        classify_edit_properties(EditProperties {
            control_type: Some(UIA_ButtonControlTypeId.0 as i32),
            has_keyboard_focus: None,
            is_enabled: None,
            is_password: None,
            value_is_read_only: None,
            text_pattern_is_read_only: None,
        }),
        EditClassification::Ineligible
    );
}

#[test]
fn focused_terminal_text_and_ide_window_controls_remain_unknown_for_guarded_routing() {
    for control_type in [
        UIA_TextControlTypeId.0 as i32,
        UIA_WindowControlTypeId.0 as i32,
        UIA_CustomControlTypeId.0 as i32,
        UIA_PaneControlTypeId.0 as i32,
        UIA_DocumentControlTypeId.0 as i32,
    ] {
        assert_eq!(
            classify_edit_properties(EditProperties {
                control_type: Some(control_type),
                has_keyboard_focus: Some(true),
                is_enabled: Some(true),
                is_password: Some(false),
                value_is_read_only: Some(false),
                text_pattern_is_read_only: Some(false),
            }),
            EditClassification::Unavailable,
            "control type {control_type} should remain unknown until native guards are checked"
        );
    }
}

#[test]
fn focused_text_and_window_controls_with_lost_focus_are_rejected() {
    for control_type in [
        UIA_TextControlTypeId.0 as i32,
        UIA_WindowControlTypeId.0 as i32,
    ] {
        assert_eq!(
            classify_edit_properties(EditProperties {
                control_type: Some(control_type),
                has_keyboard_focus: Some(false),
                ..editable_properties()
            }),
            EditClassification::Ineligible
        );
    }
}

#[test]
fn read_only_document_is_rejected_even_when_focus_metadata_is_missing() {
    assert_eq!(
        classify_edit_properties(EditProperties {
            control_type: Some(UIA_DocumentControlTypeId.0 as i32),
            has_keyboard_focus: None,
            is_enabled: Some(true),
            is_password: Some(false),
            value_is_read_only: Some(true),
            text_pattern_is_read_only: None,
        }),
        EditClassification::Ineligible
    );
}

#[test]
fn read_only_document_text_pattern_is_rejected_without_value_pattern() {
    assert_eq!(
        classify_edit_properties(EditProperties {
            control_type: Some(UIA_DocumentControlTypeId.0 as i32),
            has_keyboard_focus: Some(true),
            is_enabled: Some(true),
            is_password: Some(false),
            value_is_read_only: None,
            text_pattern_is_read_only: Some(true),
        }),
        EditClassification::Ineligible
    );
}

#[test]
fn text_pattern_probe_rejects_read_only_text_document_and_edit_controls() {
    for control_type in [
        UIA_TextControlTypeId.0 as i32,
        UIA_DocumentControlTypeId.0 as i32,
        UIA_EditControlTypeId.0 as i32,
    ] {
        let properties = EditProperties {
            control_type: Some(control_type),
            has_keyboard_focus: Some(true),
            is_enabled: Some(true),
            is_password: Some(false),
            value_is_read_only: None,
            text_pattern_is_read_only: None,
        };
        let mut access_count = 0;
        assert_eq!(
            classify_edit_properties_with_text_pattern(properties, || {
                access_count += 1;
                Some(true)
            }),
            EditClassification::Ineligible,
            "control type {control_type} should reject a read-only TextPattern"
        );
        assert_eq!(access_count, 1);
    }
}

#[test]
fn text_pattern_probe_stays_lazy_for_confirmed_edit_and_known_button() {
    let mut access_count = 0;
    assert_eq!(
        classify_edit_properties_with_text_pattern(editable_properties(), || {
            access_count += 1;
            Some(true)
        }),
        EditClassification::Editable
    );
    assert_eq!(access_count, 0);

    assert_eq!(
        classify_edit_properties_with_text_pattern(
            EditProperties {
                control_type: Some(UIA_ButtonControlTypeId.0 as i32),
                has_keyboard_focus: None,
                is_enabled: None,
                is_password: None,
                value_is_read_only: None,
                text_pattern_is_read_only: None,
            },
            || {
                access_count += 1;
                Some(true)
            }
        ),
        EditClassification::Ineligible
    );
    assert_eq!(access_count, 0);
}

#[test]
fn writable_or_unavailable_text_pattern_keeps_unknown_control_unresolved() {
    for read_only in [Some(false), None] {
        let mut access_count = 0;
        assert_eq!(
            classify_edit_properties_with_text_pattern(
                EditProperties {
                    control_type: Some(UIA_TextControlTypeId.0 as i32),
                    has_keyboard_focus: Some(true),
                    is_enabled: Some(true),
                    is_password: Some(false),
                    value_is_read_only: None,
                    text_pattern_is_read_only: None,
                },
                || {
                    access_count += 1;
                    read_only
                }
            ),
            EditClassification::Unavailable
        );
        assert_eq!(access_count, 1);
    }
}

#[test]
fn equivalent_elements_keep_the_same_opaque_token() {
    let mut registry = TokenRegistry::new();
    let first = registry.token_for(41_u32, |left, right| Ok(left == right));
    let same = registry.token_for(41_u32, |left, right| Ok(left == right));
    let other = registry.token_for(42_u32, |left, right| Ok(left == right));

    assert_eq!(first, same);
    assert_ne!(first, other);
    assert_eq!(first, Ok(ElementToken(1)));
}

#[test]
fn token_lookup_compares_most_recent_element_first() {
    let mut registry = TokenRegistry::new();
    registry
        .token_for(1_u32, |left, right| Ok(left == right))
        .unwrap();
    let most_recent = registry
        .token_for(2_u32, |left, right| Ok(left == right))
        .unwrap();
    let mut compared = Vec::new();

    let found = registry.token_for(2_u32, |cached, current| {
        compared.push(*cached);
        Ok(cached == current)
    });

    assert_eq!(found, Ok(most_recent));
    assert_eq!(compared, [2]);
}

#[test]
fn failed_comparison_evicts_only_the_unavailable_cached_element() {
    let mut registry = TokenRegistry::new();
    let older = registry
        .token_for(1_u32, |left, right| Ok(left == right))
        .unwrap();
    let stale = registry
        .token_for(2_u32, |left, right| Ok(left == right))
        .unwrap();

    let newcomer = registry.token_for(3_u32, |cached, current| {
        if *cached == 2 {
            Err(())
        } else {
            Ok(cached == current)
        }
    });
    let older_again = registry.token_for(1_u32, |left, right| Ok(left == right));
    let stale_reintroduced = registry.token_for(2_u32, |left, right| Ok(left == right));

    assert_eq!(newcomer, Ok(ElementToken(3)));
    assert_eq!(older_again, Ok(older));
    assert_ne!(stale_reintroduced, Ok(stale));
    assert_eq!(stale_reintroduced, Ok(ElementToken(4)));
}

#[test]
fn probe_reply_timeout_is_bounded() {
    let (sender, receiver) = mpsc::sync_channel::<SyncSender<()>>(1);
    let started = Instant::now();

    let result = exchange(
        &sender,
        |reply_sender: SyncSender<()>| reply_sender,
        Duration::from_millis(25),
    );

    assert_eq!(result, Err(ExchangeError::Timeout));
    assert!(started.elapsed() < Duration::from_millis(250));
    assert!(receiver.try_recv().is_ok());
}

#[test]
fn full_request_queue_returns_without_waiting_for_the_worker() {
    let (sender, _receiver) = mpsc::sync_channel::<()>(1);
    sender.try_send(()).unwrap();
    let started = Instant::now();

    let result = exchange(&sender, |_: SyncSender<()>| (), Duration::from_millis(25));

    assert_eq!(result, Err(ExchangeError::Full));
    assert!(started.elapsed() < Duration::from_millis(250));
}

#[test]
fn disconnected_worker_returns_unavailable() {
    let (sender, receiver) = mpsc::sync_channel::<()>(1);
    drop(receiver);

    assert_eq!(
        exchange(&sender, |_: SyncSender<()>| (), Duration::from_millis(25)),
        Err(ExchangeError::Disconnected)
    );
}

#[test]
fn worker_reply_disconnect_returns_unavailable() {
    let (sender, receiver) = mpsc::sync_channel::<SyncSender<()>>(1);
    let worker = std::thread::spawn(move || drop(receiver.recv().unwrap()));

    assert_eq!(
        exchange(
            &sender,
            |reply_sender: SyncSender<()>| reply_sender,
            Duration::from_millis(25)
        ),
        Err(ExchangeError::Disconnected)
    );
    worker.join().unwrap();
}
