use liuflow::core::{
    dictionary::Dictionary,
    engine::{Action, Engine, Key, Mode},
};

use super::super::super::{
    input::{
        focus::FocusTarget,
        keyboard::{CtrlSpaceAction, ShiftTapTracker},
    },
    runtime::{ModeSwitchShortcut, test_runtime},
};
use super::{
    CtrlSpaceModeSwitchOutcome, ShiftToggleDecision, apply_ctrl_space_mode_switch,
    handle_ctrl_space, shift_toggle_decision, toggle_mode_from_shift, update_hook_modifiers,
    update_modifier_event,
};

#[test]
fn shift_tap_with_changed_composition_focus_cancels_without_switching_mode() {
    let target = FocusTarget::win32(1, 2, 3);
    let changed = FocusTarget::win32(1, 4, 3);

    assert_eq!(
        shift_toggle_decision(true, Some(target), Some(changed)),
        ShiftToggleDecision::CancelComposition
    );
    assert_eq!(
        shift_toggle_decision(true, Some(target), Some(target)),
        ShiftToggleDecision::ToggleMode
    );
    assert_eq!(
        shift_toggle_decision(false, None, None),
        ShiftToggleDecision::ToggleMode
    );
    assert_eq!(
        shift_toggle_decision(true, None, None),
        ShiftToggleDecision::CancelComposition
    );
}

#[test]
fn ctrl_space_mode_switch_discards_raw_code_and_clears_composition() {
    let dictionary = Dictionary::from_json_str(r#"{"chardefs":{"a":["啊"]}}"#)
        .expect("test dictionary should be valid");
    let mut engine = Engine::new(dictionary);
    engine.set_enabled(true);
    assert_eq!(engine.process(Key::Character('a')), Action::Updated);
    assert_eq!(engine.code(), Some("a"));
    let target = FocusTarget::win32(1, 2, 3);

    assert_eq!(
        apply_ctrl_space_mode_switch(&mut engine, Some(target), Some(target)),
        CtrlSpaceModeSwitchOutcome::Toggled
    );
    assert_eq!(engine.mode(), Mode::English);
    assert_eq!(engine.code(), None);
}

#[test]
fn ctrl_space_cancels_composition_without_switching_after_focus_changes() {
    let dictionary = Dictionary::from_json_str(r#"{"chardefs":{"a":["啊"]}}"#)
        .expect("test dictionary should be valid");
    let mut engine = Engine::new(dictionary);
    engine.set_enabled(true);
    assert_eq!(engine.process(Key::Character('a')), Action::Updated);
    let target = FocusTarget::win32(1, 2, 3);
    let changed_target = FocusTarget::win32(1, 4, 3);

    assert_eq!(
        apply_ctrl_space_mode_switch(&mut engine, Some(target), Some(changed_target)),
        CtrlSpaceModeSwitchOutcome::CancelledComposition
    );
    assert_eq!(engine.mode(), Mode::Chinese);
    assert_eq!(engine.code(), None);
}

#[test]
fn shift_mode_switch_rechecks_focus_before_sending_original_code() {
    let target = FocusTarget::win32(1, 2, 3);
    let changed = FocusTarget::win32(1, 4, 3);

    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    runtime.target = Some(target);

    let mut focus_checks = 0;
    toggle_mode_from_shift(&mut runtime, || {
        focus_checks += 1;
        if focus_checks == 1 {
            Some(target)
        } else {
            Some(changed)
        }
    });

    assert_eq!(focus_checks, 2, "the pre-send focus check must still run");
    assert_eq!(runtime.engine.mode(), Mode::English);
    assert_eq!(runtime.engine.code(), None);
    assert_eq!(runtime.target, None);
    assert!(
        runtime.pending_commits.is_empty(),
        "raw code must not be queued"
    );
    assert_eq!(
        runtime.status,
        "組字已取消：前景視窗或焦點已變更，未送出原碼。"
    );

    let mut first_check_runtime = test_runtime();
    first_check_runtime.engine.set_enabled(true);
    assert_eq!(
        first_check_runtime.engine.process(Key::Character('a')),
        Action::Updated
    );
    first_check_runtime.target = Some(target);
    let mut first_focus_checks = 0;
    toggle_mode_from_shift(&mut first_check_runtime, || {
        first_focus_checks += 1;
        Some(changed)
    });

    assert_eq!(first_focus_checks, 1);
    assert_eq!(first_check_runtime.engine.mode(), Mode::Chinese);
    assert_eq!(first_check_runtime.engine.code(), None);
    assert_eq!(first_check_runtime.pending_commits.is_empty(), true);
    assert_eq!(
        first_check_runtime.status,
        "組字已取消：前景視窗或焦點已變更，未切換模式。"
    );
}

#[test]
fn excluded_shift_events_invalidate_taps_on_both_down_and_up_edges() {
    const VK_LSHIFT: u16 = 0xA0;
    let mut shift_taps = ShiftTapTracker::default();
    let mut modifiers = [false; 256];

    assert!(!update_modifier_event(
        &mut shift_taps,
        &mut modifiers,
        VK_LSHIFT,
        true,
        100,
        true,
    ));
    assert!(!update_modifier_event(
        &mut shift_taps,
        &mut modifiers,
        VK_LSHIFT,
        false,
        110,
        false,
    ));

    assert!(!update_modifier_event(
        &mut shift_taps,
        &mut modifiers,
        VK_LSHIFT,
        true,
        200,
        false,
    ));
    assert!(!update_modifier_event(
        &mut shift_taps,
        &mut modifiers,
        VK_LSHIFT,
        false,
        210,
        true,
    ));

    assert!(!update_modifier_event(
        &mut shift_taps,
        &mut modifiers,
        VK_LSHIFT,
        true,
        300,
        false,
    ));
    assert!(update_modifier_event(
        &mut shift_taps,
        &mut modifiers,
        VK_LSHIFT,
        false,
        310,
        false,
    ));
}

#[test]
fn modifier_events_keep_shift_tap_window_strictly_below_500_ms() {
    const VK_LSHIFT: u16 = 0xA0;
    let snapshot = [false; 256];

    for (duration, expected_tap) in [(499_u32, true), (500, false)] {
        let mut runtime = test_runtime();
        runtime.engine.set_enabled(true);
        runtime.mode_switch = ModeSwitchShortcut::ShiftTap;

        assert!(!update_hook_modifiers(
            &mut runtime,
            Some(VK_LSHIFT),
            true,
            100,
            false,
            &snapshot,
        ));
        assert_eq!(
            update_hook_modifiers(
                &mut runtime,
                Some(VK_LSHIFT),
                false,
                100 + duration,
                false,
                &snapshot,
            ),
            expected_tap
        );
    }
}

#[test]
fn shortcut_modifier_chord_interrupts_a_pending_shift_tap() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_LCONTROL, VK_LSHIFT, VK_SHIFT};

    let all_up_snapshot = [false; 256];
    let mut shift_down_snapshot = [false; 256];
    shift_down_snapshot[VK_SHIFT as usize] = true;
    shift_down_snapshot[VK_LSHIFT as usize] = true;
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    runtime.mode_switch = ModeSwitchShortcut::ShiftTap;

    assert!(!update_hook_modifiers(
        &mut runtime,
        Some(VK_LSHIFT),
        true,
        100,
        false,
        &all_up_snapshot,
    ));
    runtime.modifier_keys_down[VK_SHIFT as usize] = true;
    assert!(!update_hook_modifiers(
        &mut runtime,
        Some(VK_LCONTROL),
        true,
        110,
        false,
        &shift_down_snapshot,
    ));
    assert!(!update_hook_modifiers(
        &mut runtime,
        Some(VK_LCONTROL),
        false,
        115,
        false,
        &shift_down_snapshot,
    ));
    assert!(!update_hook_modifiers(
        &mut runtime,
        Some(VK_LSHIFT),
        false,
        120,
        false,
        &all_up_snapshot,
    ));
}

#[test]
fn hook_shift_decision_obeys_engine_game_mode_shortcut_and_exclusion_gates() {
    const VK_LSHIFT: u16 = 0xA0;
    let snapshot = [false; 256];
    let cases = [
        (true, false, ModeSwitchShortcut::ShiftTap, false, true),
        (false, false, ModeSwitchShortcut::ShiftTap, false, false),
        (true, true, ModeSwitchShortcut::ShiftTap, false, false),
        (true, false, ModeSwitchShortcut::CtrlSpace, false, false),
        (true, false, ModeSwitchShortcut::ShiftTap, true, false),
    ];

    for (engine_enabled, game_mode, mode_switch, excluded, expected) in cases {
        let mut runtime = test_runtime();
        runtime.engine.set_enabled(engine_enabled);
        runtime.game_mode = game_mode;
        runtime.mode_switch = mode_switch;

        assert!(!update_hook_modifiers(
            &mut runtime,
            Some(VK_LSHIFT),
            true,
            100,
            excluded,
            &snapshot,
        ));
        assert_eq!(
            update_hook_modifiers(
                &mut runtime,
                Some(VK_LSHIFT),
                false,
                110,
                excluded,
                &snapshot,
            ),
            expected
        );
    }
}

#[test]
fn ctrl_space_events_consume_repeat_and_release_after_control_is_lifted() {
    const VK_LCONTROL: u16 = 0xA2;
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    runtime.mode_switch = ModeSwitchShortcut::CtrlSpace;
    runtime.modifier_keys_down[VK_LCONTROL as usize] = true;

    assert_eq!(
        handle_ctrl_space(&mut runtime, 0, true),
        CtrlSpaceAction::ToggleMode
    );

    runtime.modifier_keys_down[VK_LCONTROL as usize] = false;
    assert_eq!(
        handle_ctrl_space(&mut runtime, 0, true),
        CtrlSpaceAction::Consume
    );
    assert_eq!(
        handle_ctrl_space(&mut runtime, 0, false),
        CtrlSpaceAction::Consume
    );
    assert_eq!(
        handle_ctrl_space(&mut runtime, 0, true),
        CtrlSpaceAction::PassThrough
    );
    assert_eq!(
        handle_ctrl_space(&mut runtime, 0, false),
        CtrlSpaceAction::PassThrough
    );

    runtime.modifier_keys_down[VK_LCONTROL as usize] = true;
    assert_eq!(
        handle_ctrl_space(&mut runtime, 0, true),
        CtrlSpaceAction::ToggleMode
    );
}

#[test]
fn ctrl_space_does_not_promote_a_passed_or_alt_modified_space_repeat() {
    const VK_LCONTROL: u16 = 0xA2;
    const LLKHF_ALTDOWN: u32 = 0x20;
    let mut runtime = test_runtime();
    runtime.engine.set_enabled(true);
    runtime.mode_switch = ModeSwitchShortcut::CtrlSpace;

    assert_eq!(
        handle_ctrl_space(&mut runtime, 0, true),
        CtrlSpaceAction::PassThrough
    );
    runtime.modifier_keys_down[VK_LCONTROL as usize] = true;
    assert_eq!(
        handle_ctrl_space(&mut runtime, 0, true),
        CtrlSpaceAction::PassThrough
    );
    assert_eq!(
        handle_ctrl_space(&mut runtime, 0, false),
        CtrlSpaceAction::PassThrough
    );
    assert_eq!(
        handle_ctrl_space(&mut runtime, 0, true),
        CtrlSpaceAction::ToggleMode
    );
    assert_eq!(
        handle_ctrl_space(&mut runtime, 0, false),
        CtrlSpaceAction::Consume
    );

    let mut modified_runtime = test_runtime();
    modified_runtime.engine.set_enabled(true);
    modified_runtime.mode_switch = ModeSwitchShortcut::CtrlSpace;
    modified_runtime.modifier_keys_down[VK_LCONTROL as usize] = true;

    assert_eq!(
        handle_ctrl_space(&mut modified_runtime, LLKHF_ALTDOWN, true),
        CtrlSpaceAction::PassThrough
    );
    assert_eq!(
        handle_ctrl_space(&mut modified_runtime, 0, true),
        CtrlSpaceAction::PassThrough
    );
    assert_eq!(
        handle_ctrl_space(&mut modified_runtime, 0, false),
        CtrlSpaceAction::PassThrough
    );
    assert_eq!(
        handle_ctrl_space(&mut modified_runtime, 0, true),
        CtrlSpaceAction::ToggleMode
    );
}

#[test]
fn ctrl_space_requires_engine_and_shortcut_permissions() {
    const VK_LCONTROL: u16 = 0xA2;
    for (engine_enabled, game_mode, shortcut) in [
        (false, false, ModeSwitchShortcut::CtrlSpace),
        (true, true, ModeSwitchShortcut::CtrlSpace),
        (true, false, ModeSwitchShortcut::ShiftTap),
    ] {
        let mut runtime = test_runtime();
        runtime.engine.set_enabled(engine_enabled);
        runtime.game_mode = game_mode;
        runtime.mode_switch = shortcut;
        runtime.modifier_keys_down[VK_LCONTROL as usize] = true;

        assert_eq!(
            handle_ctrl_space(&mut runtime, 0, true),
            CtrlSpaceAction::PassThrough
        );
    }
}
