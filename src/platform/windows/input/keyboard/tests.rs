use super::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_OEM_2;
#[test]
fn injected_keyboard_flags_are_detected() {
    assert!(!is_injected_event(0));
    assert!(is_injected_event(0x10));
    assert!(is_injected_event(0x02));
}

#[test]
fn injected_event_routing_preserves_foreign_engine_input_but_excludes_game_mode_scanner() {
    let physical = keyboard_event_origin(0, 0);
    assert!(!physical.bypasses_engine());
    assert!(!physical.resets_game_mode_recognizer());
    assert!(physical.can_feed_game_mode_recognizer());

    let foreign_injected = keyboard_event_origin(1, 0x10);
    assert!(!foreign_injected.bypasses_engine());
    assert!(foreign_injected.resets_game_mode_recognizer());
    assert!(!foreign_injected.can_feed_game_mode_recognizer());

    let liuflow_injected = keyboard_event_origin(INJECTION_TAG, 0x10);
    assert!(liuflow_injected.bypasses_engine());
    assert!(liuflow_injected.resets_game_mode_recognizer());
    assert!(!liuflow_injected.can_feed_game_mode_recognizer());
}

#[test]
fn shift_can_type_ascii_uppercase_without_breaking_game_mode_suffix() {
    assert!(!modifier_breaks_game_mode_command(VK_LSHIFT));
    assert!(!modifier_breaks_game_mode_command(VK_RSHIFT));
    assert!(modifier_breaks_game_mode_command(VK_LCONTROL));
    assert!(modifier_breaks_game_mode_command(VK_LMENU));
    assert!(modifier_breaks_game_mode_command(VK_LWIN));
}

#[test]
fn maps_period_key_when_unmodified() {
    assert_eq!(
        map_key_with_modifiers(VK_OEM_PERIOD as u32, KeyModifiers::default()),
        Key::Character('.')
    );
}

#[test]
fn leaves_shifted_or_alt_period_key_unmodified() {
    assert_eq!(
        map_key_with_modifiers(
            VK_OEM_PERIOD as u32,
            KeyModifiers {
                shift: true,
                ..KeyModifiers::default()
            }
        ),
        Key::Shortcut
    );
    assert_eq!(
        map_key_with_modifiers(
            VK_OEM_PERIOD as u32,
            KeyModifiers {
                alt: true,
                ..KeyModifiers::default()
            }
        ),
        Key::Shortcut
    );
    assert_eq!(
        map_key_with_modifiers(
            VK_OEM_PERIOD as u32,
            KeyModifiers {
                control: true,
                ..KeyModifiers::default()
            }
        ),
        Key::Shortcut
    );
}

#[test]
fn maps_unmodified_ascii_raw_punctuation_keys() {
    for (virtual_key, character) in [
        (VK_OEM_COMMA, ','),
        (VK_OEM_PERIOD, '.'),
        (VK_OEM_1, ';'),
        (VK_OEM_7, '\''),
    ] {
        assert_eq!(
            map_key_with_modifiers(virtual_key as u32, KeyModifiers::default()),
            Key::Character(character)
        );
    }
}

#[test]
fn maps_unmodified_slash_key_to_raw_ascii() {
    assert_eq!(
        map_key_with_modifiers(VK_OEM_2 as u32, KeyModifiers::default()),
        Key::Character('/')
    );
}

#[test]
fn maps_physical_plus_and_minus_keys_for_zoom_commands() {
    assert_eq!(
        map_key_with_modifiers(
            VK_OEM_PLUS as u32,
            KeyModifiers {
                shift: true,
                ..KeyModifiers::default()
            }
        ),
        Key::Character('+')
    );
    assert_eq!(
        map_key_with_modifiers(VK_OEM_MINUS as u32, KeyModifiers::default()),
        Key::Character('-')
    );

    assert_eq!(
        map_key_with_modifiers(VK_OEM_PLUS as u32, KeyModifiers::default()),
        Key::Other
    );
    assert_eq!(
        map_key_with_modifiers(
            VK_OEM_MINUS as u32,
            KeyModifiers {
                shift: true,
                ..KeyModifiers::default()
            }
        ),
        Key::Other
    );
}

#[test]
fn modified_ascii_punctuation_passes_through_without_cancelling_composition() {
    let punctuation = [VK_OEM_COMMA, VK_OEM_PERIOD, VK_OEM_1, VK_OEM_7];
    let modifiers = [
        KeyModifiers {
            shift: true,
            ..KeyModifiers::default()
        },
        KeyModifiers {
            control: true,
            ..KeyModifiers::default()
        },
        KeyModifiers {
            alt: true,
            ..KeyModifiers::default()
        },
        KeyModifiers {
            windows: true,
            ..KeyModifiers::default()
        },
    ];

    for virtual_key in punctuation {
        for modifier in modifiers {
            assert_eq!(
                map_key_with_modifiers(virtual_key as u32, modifier),
                Key::Shortcut
            );
        }
    }
}

#[test]
fn modified_slash_passes_through_without_cancelling_composition() {
    for modifier in [
        KeyModifiers {
            shift: true,
            ..KeyModifiers::default()
        },
        KeyModifiers {
            control: true,
            ..KeyModifiers::default()
        },
        KeyModifiers {
            alt: true,
            ..KeyModifiers::default()
        },
        KeyModifiers {
            windows: true,
            ..KeyModifiers::default()
        },
    ] {
        assert_eq!(
            map_key_with_modifiers(VK_OEM_2 as u32, modifier),
            Key::Shortcut
        );
    }
}

#[test]
fn win_modified_letters_are_not_input_codes() {
    assert_eq!(
        map_key_with_modifiers(
            b'E' as u32,
            KeyModifiers {
                windows: true,
                ..KeyModifiers::default()
            }
        ),
        Key::Shortcut
    );
}

#[test]
fn shift_space_pages_but_other_modified_space_passes_through() {
    assert_eq!(
        map_key_with_modifiers(
            VK_SPACE as u32,
            KeyModifiers {
                control: true,
                ..KeyModifiers::default()
            }
        ),
        Key::Shortcut
    );
    for modifiers in [
        KeyModifiers {
            control: true,
            shift: true,
            ..KeyModifiers::default()
        },
        KeyModifiers {
            alt: true,
            shift: true,
            ..KeyModifiers::default()
        },
        KeyModifiers {
            windows: true,
            shift: true,
            ..KeyModifiers::default()
        },
    ] {
        assert_eq!(
            map_key_with_modifiers(VK_SPACE as u32, modifiers),
            Key::Shortcut
        );
    }
    assert_eq!(
        map_key_with_modifiers(
            VK_SPACE as u32,
            KeyModifiers {
                shift: true,
                ..KeyModifiers::default()
            }
        ),
        Key::NextPage
    );
}

#[test]
fn shift_enter_is_not_a_raw_code_commit_key() {
    assert_eq!(
        map_key_with_modifiers(
            VK_RETURN as u32,
            KeyModifiers {
                shift: true,
                ..KeyModifiers::default()
            }
        ),
        Key::Shortcut
    );
}

#[test]
fn preserves_unmodified_control_keys_and_shifted_letter_codes() {
    assert_eq!(
        map_key_with_modifiers(VK_SPACE as u32, KeyModifiers::default()),
        Key::Space
    );
    assert_eq!(
        map_key_with_modifiers(VK_RETURN as u32, KeyModifiers::default()),
        Key::Enter
    );
    assert_eq!(
        map_key_with_modifiers(
            b'A' as u32,
            KeyModifiers {
                shift: true,
                ..KeyModifiers::default()
            }
        ),
        Key::Character('A')
    );
}

#[test]
fn maps_unmodified_top_row_and_numpad_digits_to_zero_based_indices() {
    for digit in 0..=9u8 {
        assert_eq!(
            map_key_with_modifiers(0x30 + digit as u32, KeyModifiers::default()),
            Key::Digit(digit)
        );
        assert_eq!(
            map_key_with_modifiers(0x60 + digit as u32, KeyModifiers::default()),
            Key::Digit(digit)
        );
    }
}

#[test]
fn modified_top_row_and_numpad_digits_are_not_selection_keys() {
    let modifiers = [
        KeyModifiers {
            control: true,
            ..KeyModifiers::default()
        },
        KeyModifiers {
            alt: true,
            ..KeyModifiers::default()
        },
        KeyModifiers {
            shift: true,
            ..KeyModifiers::default()
        },
        KeyModifiers {
            windows: true,
            ..KeyModifiers::default()
        },
    ];
    for digit in 0..=9u32 {
        for virtual_key in [0x30 + digit, 0x60 + digit] {
            for modifier in modifiers {
                assert_eq!(
                    map_key_with_modifiers(virtual_key, modifier),
                    if modifier.control || modifier.alt || modifier.windows {
                        Key::Shortcut
                    } else {
                        Key::Other
                    }
                );
            }
        }
    }
}

#[test]
fn consumes_swallowed_selection_and_commit_repeats_after_composition_clears() {
    for key in [Key::Digit(2), Key::Space, Key::NextPage, Key::Enter] {
        assert!(should_consume_swallowed_repeat(key, true, false));
        assert!(should_consume_swallowed_repeat(key, true, true));
        assert!(!should_consume_swallowed_repeat(key, false, false));
    }
}

#[test]
fn backspace_repeats_delete_while_composing_but_stop_after_clear() {
    assert!(!should_consume_swallowed_repeat(Key::Backspace, true, true));
    assert!(should_consume_swallowed_repeat(Key::Backspace, true, false));
    assert!(!should_consume_swallowed_repeat(
        Key::Character('a'),
        true,
        false
    ));
}

#[test]
fn shift_tap_uses_wrapping_event_time_and_repeat_does_not_restart_it() {
    let mut tracker = ShiftTapTracker::default();
    let mut pressed = [false; 256];

    assert!(!tracker.update(VK_LSHIFT, true, u32::MAX - 100, &mut pressed));
    assert!(!tracker.update(VK_LSHIFT, true, u32::MAX - 20, &mut pressed));
    assert!(tracker.update(VK_LSHIFT, false, 100, &mut pressed));
}

#[test]
fn long_shift_hold_does_not_make_a_tap() {
    let mut tracker = ShiftTapTracker::default();
    let mut pressed = [false; 256];

    tracker.update(VK_LSHIFT, true, 100, &mut pressed);
    tracker.update(VK_LSHIFT, true, 590, &mut pressed);

    assert!(!tracker.update(VK_LSHIFT, false, 600, &mut pressed));
}

#[test]
fn another_physical_key_invalidates_a_shift_tap() {
    let mut tracker = ShiftTapTracker::default();
    let mut pressed = [false; 256];

    tracker.update(VK_LSHIFT, true, 100, &mut pressed);
    tracker.invalidate_pending();

    assert!(!tracker.update(VK_LSHIFT, false, 150, &mut pressed));
}

#[test]
fn shortcut_modifier_invalidates_shift_tap_even_when_released_first() {
    let mut tracker = ShiftTapTracker::default();
    let mut pressed = [false; 256];

    tracker.update(VK_LCONTROL, true, 90, &mut pressed);
    tracker.update(VK_LSHIFT, true, 100, &mut pressed);
    tracker.update(VK_LCONTROL, false, 110, &mut pressed);

    assert!(!tracker.update(VK_LSHIFT, false, 120, &mut pressed));
}

#[test]
fn left_right_and_generic_shortcut_modifiers_invalidate_shift_taps() {
    for modifier in [
        VK_CONTROL,
        VK_LCONTROL,
        VK_RCONTROL,
        VK_MENU,
        VK_LMENU,
        VK_RMENU,
        VK_LWIN,
        VK_RWIN,
    ] {
        let mut tracker = ShiftTapTracker::default();
        let mut pressed = [false; 256];
        tracker.update(VK_LSHIFT, true, 100, &mut pressed);

        tracker.update(modifier, true, 110, &mut pressed);
        assert!(pressed[modifier as usize]);
        tracker.update(modifier, false, 120, &mut pressed);
        assert!(!pressed[modifier as usize]);

        assert!(!tracker.update(VK_LSHIFT, false, 130, &mut pressed));
    }
}

#[test]
fn overlapping_left_and_right_shift_taps_are_both_invalidated() {
    for release_order in [[VK_LSHIFT, VK_RSHIFT], [VK_RSHIFT, VK_LSHIFT]] {
        let mut tracker = ShiftTapTracker::default();
        let mut pressed = [false; 256];
        tracker.update(VK_LSHIFT, true, 100, &mut pressed);
        tracker.update(VK_RSHIFT, true, 120, &mut pressed);

        assert!(!tracker.update(release_order[0], false, 130, &mut pressed));
        assert!(!tracker.update(release_order[1], false, 140, &mut pressed));
    }
}

#[test]
fn generic_shift_uses_scan_code_to_track_left_and_right_sides() {
    let left = normalize_virtual_key(VK_SHIFT as u32, 0x2a) as u16;
    let right = normalize_virtual_key(VK_SHIFT as u32, 0x36) as u16;
    assert_eq!(normalize_virtual_key(VK_SHIFT as u32, 0), VK_SHIFT as u32);

    let mut tracker = ShiftTapTracker::default();
    let mut pressed = [false; 256];
    tracker.update(left, true, 100, &mut pressed);
    assert!(tracker.update(left, false, 150, &mut pressed));
    tracker.update(right, true, 200, &mut pressed);
    assert!(tracker.update(right, false, 250, &mut pressed));
}

#[test]
fn reconciliation_recovers_missed_shortcut_and_shift_releases() {
    let mut tracker = ShiftTapTracker::default();
    let mut pressed = [false; 256];
    tracker.update(VK_LCONTROL, true, 90, &mut pressed);
    let snapshot = [false; 256];

    reconcile_modifier_state(&mut tracker, &mut pressed, &snapshot, None);

    assert!(!pressed[VK_LCONTROL as usize]);
    assert_eq!(
        map_key_with_modifiers(
            b'A' as u32,
            KeyModifiers {
                control: any_key_down(&[VK_CONTROL, VK_LCONTROL, VK_RCONTROL], &pressed),
                ..KeyModifiers::default()
            }
        ),
        Key::Character('a')
    );

    tracker.update(VK_LSHIFT, true, 100, &mut pressed);
    reconcile_modifier_state(&mut tracker, &mut pressed, &snapshot, None);

    assert!(!pressed[VK_LSHIFT as usize]);
    assert!(!tracker.update(VK_LSHIFT, false, 150, &mut pressed));
}

#[test]
fn reconciliation_excludes_current_modifier_key_until_its_event_is_applied() {
    let mut tracker = ShiftTapTracker::default();
    let mut pressed = [false; 256];
    let mut snapshot = [false; 256];
    snapshot[VK_LSHIFT as usize] = true;

    reconcile_modifier_state(&mut tracker, &mut pressed, &snapshot, Some(VK_LCONTROL));
    assert!(!pressed[VK_LCONTROL as usize]);
    assert!(pressed[VK_LSHIFT as usize]);
    tracker.update(VK_LCONTROL, true, 10, &mut pressed);
    assert!(pressed[VK_LCONTROL as usize]);

    snapshot[VK_LCONTROL as usize] = true;
    reconcile_modifier_state(&mut tracker, &mut pressed, &snapshot, Some(VK_LCONTROL));
    assert!(pressed[VK_LCONTROL as usize]);
    tracker.update(VK_LCONTROL, false, 20, &mut pressed);
    assert!(!pressed[VK_LCONTROL as usize]);
}

#[test]
fn plain_ctrl_space_rejects_alt_windows_and_shift_modifiers() {
    assert!(is_plain_ctrl_space(KeyModifiers {
        control: true,
        ..KeyModifiers::default()
    }));
    for modifier in [
        KeyModifiers {
            control: true,
            alt: true,
            ..KeyModifiers::default()
        },
        KeyModifiers {
            control: true,
            windows: true,
            ..KeyModifiers::default()
        },
        KeyModifiers {
            control: true,
            shift: true,
            ..KeyModifiers::default()
        },
        KeyModifiers::default(),
    ] {
        assert!(!is_plain_ctrl_space(modifier));
    }
}

#[test]
fn disabled_ctrl_space_setting_passes_space_press_and_release() {
    let mut tracker = CtrlSpaceKeyTracker::default();

    assert_eq!(
        tracker.update(true, false, true),
        CtrlSpaceAction::PassThrough
    );
    assert_eq!(
        tracker.update(false, false, false),
        CtrlSpaceAction::PassThrough
    );
}

#[test]
fn modified_space_press_does_not_become_ctrl_space_on_a_repeat() {
    let mut tracker = CtrlSpaceKeyTracker::default();

    assert_eq!(
        tracker.update(true, true, false),
        CtrlSpaceAction::PassThrough
    );
    assert_eq!(
        tracker.update(true, true, true),
        CtrlSpaceAction::PassThrough
    );
    assert_eq!(
        tracker.update(false, true, true),
        CtrlSpaceAction::PassThrough
    );
}

#[test]
fn ctrl_space_switches_once_and_consumes_repeats_and_key_up() {
    let mut tracker = CtrlSpaceKeyTracker::default();

    assert_eq!(
        tracker.update(true, true, true),
        CtrlSpaceAction::ToggleMode
    );
    assert_eq!(tracker.update(true, true, true), CtrlSpaceAction::Consume);
    assert_eq!(tracker.update(true, true, false), CtrlSpaceAction::Consume);
    assert_eq!(
        tracker.update(false, false, false),
        CtrlSpaceAction::Consume
    );
    assert_eq!(
        tracker.update(false, true, false),
        CtrlSpaceAction::PassThrough
    );
}
