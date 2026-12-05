use super::super::input::keyboard::{CtrlSpaceKeyTracker, KeyModifiers, KeyboardEventOrigin};
use super::ordinary_key::{
    clear_full_width_key, input_focus_decision, process_with_width_fallback,
    record_full_width_key_result, shift_space_decision, should_consume_width_repeat,
};
use super::*;
use liuflow::core::pinyin::PinyinDictionary;
use liuflow::core::width::{CharacterWidth, ShiftSpaceAction};
use liuflow::core::{
    dictionary::Dictionary,
    engine::{Action, Engine, Key, Mode},
};

#[test]
fn reentrant_self_injected_reset_is_deferred_until_runtime_borrow_is_released() {
    use std::cell::{Cell, RefCell};

    let pending = Cell::new(false);
    let state = RefCell::new(false);
    let active_runtime_borrow = state.borrow_mut();

    let reset_now = super::reset_game_mode_state(&pending, &state, |was_reset| *was_reset = true);

    assert!(
        !reset_now,
        "a reentrant hook must not panic or borrow Runtime"
    );
    assert!(pending.get(), "the reset must remain pending");
    drop(active_runtime_borrow);

    assert!(super::apply_pending_game_mode_reset(
        &pending,
        &state,
        |was_reset| {
            *was_reset = true;
        }
    ));
    assert!(!pending.get());
    assert!(*state.borrow());
}

#[test]
fn diagnostic_focus_state_keeps_strict_and_compatibility_results_distinct() {
    let strict = FocusObservation::Editable(FocusTarget::win32(0x1100, 0x2200, 37));
    let compatible = FocusObservation::Editable(FocusTarget::compatibility(0x1100, 0x2200, 37, 2));
    let compatible_ineligible =
        FocusObservation::Ineligible(FocusTarget::compatibility(0x1100, 0x2200, 37, 2));
    let strict_unknown = FocusObservation::Timeout { foreground: 0x1100 };

    assert_eq!(
        super::super::diagnostics::instrumentation::focus_state(strict, false),
        super::super::diagnostics::FocusState::StrictEditable
    );
    assert_eq!(
        super::super::diagnostics::instrumentation::focus_state(compatible, false),
        super::super::diagnostics::FocusState::CompatibilityEditable
    );
    assert_eq!(
        super::super::diagnostics::instrumentation::focus_state(compatible_ineligible, false),
        super::super::diagnostics::FocusState::CompatibilityIneligible
    );
    assert_eq!(
        super::super::diagnostics::instrumentation::focus_state(strict_unknown, true),
        super::super::diagnostics::FocusState::CompatibilityTimeout
    );
}

#[test]
fn diagnostic_focus_routing_distinguishes_held_guard_and_fresh_pass_through() {
    let observation = FocusObservation::Timeout { foreground: 1 };
    let mut guard = super::super::input::focus::FocusPassThroughGuard::default();
    guard.block_after_passthrough(observation, 10);
    assert!(guard.must_pass_through(observation));
    let fresh = input_focus_decision(false, None, observation);
    assert_eq!(fresh, InputFocusDecision::PassThrough);
    assert_ne!(
        super::super::diagnostics::FocusState::FreshPassThrough,
        super::super::diagnostics::FocusState::GuardHeld
    );
    assert_eq!(
        super::super::diagnostics::instrumentation::input_focus_state(fresh),
        Some(super::super::diagnostics::FocusState::FreshPassThrough)
    );
    assert_eq!(
        super::super::diagnostics::instrumentation::input_focus_state(input_focus_decision(
            true,
            Some(FocusTarget::win32(1, 2, 3)),
            observation
        )),
        Some(super::super::diagnostics::FocusState::Blocked)
    );
    let editable = FocusObservation::Editable(FocusTarget::win32(1, 2, 3));
    assert_eq!(
        super::super::diagnostics::instrumentation::input_focus_state(input_focus_decision(
            false, None, editable
        )),
        None
    );
}

#[test]
fn selected_operation_cancels_on_nonself_keydowns_except_physical_finishing_repeat() {
    assert!(!should_cancel_selected_operation(
        KeyboardEventOrigin::Physical,
        true,
        true,
    ));
    assert!(should_cancel_selected_operation(
        KeyboardEventOrigin::Physical,
        true,
        false,
    ));
    assert!(should_cancel_selected_operation(
        KeyboardEventOrigin::ForeignInjected,
        true,
        true,
    ));
    // Modifier and ordinary keydowns share this early cancellation gate.
    assert!(should_cancel_selected_operation(
        KeyboardEventOrigin::Physical,
        true,
        false,
    ));
    assert!(!should_cancel_selected_operation(
        KeyboardEventOrigin::Physical,
        false,
        false,
    ));
    assert!(!should_cancel_selected_operation(
        KeyboardEventOrigin::LiuFlowInjected,
        true,
        false,
    ));
}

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
fn shift_space_policy_pages_first_then_obeys_the_width_switch_permission() {
    let shift = KeyModifiers {
        shift: true,
        ..KeyModifiers::default()
    };

    assert_eq!(
        shift_space_decision(true, VK_SPACE as u32, shift, false, 2),
        Some(ShiftSpaceAction::NextPage)
    );
    assert_eq!(
        shift_space_decision(true, VK_SPACE as u32, shift, true, 1),
        Some(ShiftSpaceAction::ToggleWidth)
    );
    assert_eq!(
        shift_space_decision(true, VK_SPACE as u32, shift, false, 1),
        Some(ShiftSpaceAction::PassThrough)
    );
    // Space repeats from a swallowed candidate commit remain consumed when the
    // width-switch policy now passes Shift+Space through to the host.
    assert!(should_consume_width_repeat(
        Key::NextPage,
        true,
        false,
        false,
        CharacterWidth::Full,
    ));
    assert!(!should_consume_width_repeat(
        Key::NextPage,
        false,
        false,
        false,
        CharacterWidth::Full,
    ));
    assert_eq!(
        shift_space_decision(false, VK_SPACE as u32, shift, true, 1),
        None
    );

    for modifiers in [
        KeyModifiers {
            control: true,
            ..shift
        },
        KeyModifiers { alt: true, ..shift },
        KeyModifiers {
            windows: true,
            ..shift
        },
    ] {
        assert_eq!(
            shift_space_decision(true, VK_SPACE as u32, modifiers, true, 1),
            None
        );
    }
}

#[test]
fn repeat_filter_allows_direct_wide_repeats_in_full_width_even_during_composition() {
    assert!(should_consume_width_repeat(
        Key::Digit(1),
        true,
        false,
        false,
        CharacterWidth::Full,
    ));
    assert!(!should_consume_width_repeat(
        Key::Digit(1),
        true,
        false,
        true,
        CharacterWidth::Full,
    ));
    assert!(!should_consume_width_repeat(
        Key::Character('a'),
        true,
        true,
        true,
        CharacterWidth::Full,
    ));
    assert!(should_consume_width_repeat(
        Key::Character('a'),
        true,
        false,
        true,
        CharacterWidth::Half,
    ));

    let mut full_width_keys = [false; 256];
    let mut swallowed_keys = [false; 256];
    full_width_keys[b' ' as usize] = true;
    swallowed_keys[b' ' as usize] = true;
    clear_full_width_key(&mut full_width_keys, b' ' as usize);
    assert!(!full_width_keys[b' ' as usize]);
    assert!(swallowed_keys[b' ' as usize]);
}

#[test]
fn held_wide_digit_can_select_once_then_its_following_repeat_is_swallowed() {
    let dictionary = Dictionary::from_json_str(r#"{"chardefs":{"a":["啊"]}}"#)
        .expect("test dictionary should be valid");
    let mut engine = Engine::new(dictionary);
    engine.set_enabled(true);

    // The initial keydown is handled as direct full-width text and remains held.
    let (action, emitted_full_width) =
        process_with_width_fallback(&mut engine, Key::Digit(0), CharacterWidth::Full, Some('0'));
    assert_eq!(action, Action::Commit("０".to_owned()));
    assert!(emitted_full_width);
    let mut full_width_keys = [false; 256];
    let digit = b'0' as usize;
    record_full_width_key_result(&mut full_width_keys, digit, emitted_full_width);
    assert!(full_width_keys[digit]);

    // A different held key starts Chinese composition while the digit is still down.
    let (action, emitted_full_width) = process_with_width_fallback(
        &mut engine,
        Key::Character('a'),
        CharacterWidth::Full,
        Some('a'),
    );
    assert_eq!(action, Action::Updated);
    record_full_width_key_result(&mut full_width_keys, b'a' as usize, emitted_full_width);
    assert!(engine.code().is_some());

    // Its first autorepeat is now a candidate selection, so it must reach Engine.
    assert!(!should_consume_width_repeat(
        Key::Digit(0),
        true,
        true,
        full_width_keys[digit],
        CharacterWidth::Full,
    ));
    let (action, emitted_full_width) =
        process_with_width_fallback(&mut engine, Key::Digit(0), CharacterWidth::Full, Some('0'));
    assert_eq!(action, Action::Commit("啊".to_owned()));
    assert!(!emitted_full_width);
    record_full_width_key_result(&mut full_width_keys, digit, emitted_full_width);
    assert!(!full_width_keys[digit]);

    // Further autorepeats from the same keydown are swallowed as ordinary repeats.
    assert!(should_consume_width_repeat(
        Key::Digit(0),
        true,
        false,
        full_width_keys[digit],
        CharacterWidth::Full,
    ));
}

#[test]
fn consumed_ctrl_space_release_clears_width_marker_but_keeps_swallow_state() {
    let mut tracker = CtrlSpaceKeyTracker::default();
    let mut full_width_keys = [false; 256];
    let mut swallowed_keys = [false; 256];
    let space = VK_SPACE as usize;
    full_width_keys[space] = true;
    swallowed_keys[space] = true;

    assert_eq!(
        tracker.update(true, true, true),
        CtrlSpaceAction::ToggleMode
    );
    clear_full_width_key(&mut full_width_keys, space);
    assert_eq!(tracker.update(false, true, false), CtrlSpaceAction::Consume);

    assert!(!full_width_keys[space]);
    assert!(swallowed_keys[space]);
}

#[test]
fn unavailable_key_events_preserve_only_previously_swallowed_pairs() {
    let mut swallowed_keys = [false; 256];
    let mut command_key_repeat = super::super::runtime::CommandKeyRepeatState::default();
    let mut ctrl_space_keys = CtrlSpaceKeyTracker::default();
    let mut game_mode_commands =
        super::super::input::game_mode::GameModeCommandRecognizer::default();

    macro_rules! key_event {
        ($virtual_key:expr, $is_down:expr) => {
            unavailable_key_event_consumed(
                &mut swallowed_keys,
                &mut command_key_repeat,
                &mut ctrl_space_keys,
                &mut game_mode_commands,
                $virtual_key as u32,
                $is_down,
            )
        };
    }

    assert!(!key_event!(b'A', true));
    assert!(!key_event!(b'A', false));

    swallowed_keys[b'B' as usize] = true;
    assert!(key_event!(b'B', true));
    assert!(key_event!(b'B', false));
    assert!(!swallowed_keys[b'B' as usize]);
    assert!(!key_event!(b'B', true));
    assert!(!key_event!(b'B', false));

    command_key_repeat.begin(b'C' as usize);
    assert!(!key_event!(b'D', true));
    assert!(!key_event!(b'D', false));
    assert!(key_event!(b'C', true));
    assert!(key_event!(b'C', true));
    assert!(key_event!(b'C', false));
    assert!(!command_key_repeat.swallows_keydown(b'C' as usize));
    assert!(!key_event!(b'C', true));
    assert!(!key_event!(b'C', false));

    let space = VK_SPACE as u32;
    let space_index = space as usize;
    assert_eq!(
        ctrl_space_keys.update(true, true, true),
        CtrlSpaceAction::ToggleMode
    );
    assert!(key_event!(space, true));
    assert!(key_event!(space, true));
    assert!(key_event!(space, false));
    assert!(!key_event!(space, true));
    assert!(!key_event!(space, false));

    assert_eq!(
        ctrl_space_keys.update(true, true, true),
        CtrlSpaceAction::ToggleMode
    );
    swallowed_keys[space_index] = true;
    command_key_repeat.begin(space_index);
    assert!(key_event!(space, true));
    assert!(key_event!(space, false));
    assert!(!swallowed_keys[space_index]);
    assert!(!command_key_repeat.swallows_keydown(space_index));
    assert!(!key_event!(space, true));
    assert!(!key_event!(space, false));

    assert!(!key_event!(256, true));
    assert!(!key_event!(256, false));
}

#[test]
fn unavailable_key_release_releases_game_mode_recognizer_key() {
    let mut swallowed_keys = [false; 256];
    let mut command_key_repeat = super::super::runtime::CommandKeyRepeatState::default();
    let mut ctrl_space_keys = CtrlSpaceKeyTracker::default();
    let mut game_mode_commands =
        super::super::input::game_mode::GameModeCommandRecognizer::default();
    let focus = Some(super::super::input::focus::FocusTarget::win32(1, 2, 3));

    assert!(game_mode_commands.begin_lock_suffix(1, focus, Key::Character('l'), b'L' as u16,));
    assert!(!unavailable_key_event_consumed(
        &mut swallowed_keys,
        &mut command_key_repeat,
        &mut ctrl_space_keys,
        &mut game_mode_commands,
        b'L' as u32,
        false,
    ));
    assert!(!game_mode_commands.observe_lock_suffix_keydown(
        1,
        focus,
        b'L' as u16,
        Key::Character('o'),
        true,
    ));
    assert!(!game_mode_commands.observe_lock_suffix_keydown(
        1,
        focus,
        b'C' as u16,
        Key::Character('c'),
        true,
    ));
    assert!(game_mode_commands.observe_lock_suffix_keydown(
        1,
        focus,
        b'K' as u16,
        Key::Character('k'),
        true,
    ));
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
    use super::super::runtime::ModeSwitchShortcut;

    const VK_LSHIFT: u16 = 0xA0;
    let snapshot = [false; 256];

    for (duration, expected_tap) in [(499_u32, true), (500, false)] {
        let mut runtime = super::super::runtime::test_runtime();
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
    use super::super::runtime::ModeSwitchShortcut;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_LCONTROL, VK_LSHIFT, VK_SHIFT};

    let all_up_snapshot = [false; 256];
    let mut shift_down_snapshot = [false; 256];
    shift_down_snapshot[VK_SHIFT as usize] = true;
    shift_down_snapshot[VK_LSHIFT as usize] = true;
    let mut runtime = super::super::runtime::test_runtime();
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
    use super::super::runtime::ModeSwitchShortcut;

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
        let mut runtime = super::super::runtime::test_runtime();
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
    use super::super::runtime::ModeSwitchShortcut;

    const VK_LCONTROL: u16 = 0xA2;
    let mut runtime = super::super::runtime::test_runtime();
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
    use super::super::runtime::ModeSwitchShortcut;

    const VK_LCONTROL: u16 = 0xA2;
    const LLKHF_ALTDOWN: u32 = 0x20;
    let mut runtime = super::super::runtime::test_runtime();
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

    let mut modified_runtime = super::super::runtime::test_runtime();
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
    use super::super::runtime::ModeSwitchShortcut;

    const VK_LCONTROL: u16 = 0xA2;
    for (engine_enabled, game_mode, shortcut) in [
        (false, false, ModeSwitchShortcut::CtrlSpace),
        (true, true, ModeSwitchShortcut::CtrlSpace),
        (true, false, ModeSwitchShortcut::ShiftTap),
    ] {
        let mut runtime = super::super::runtime::test_runtime();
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

#[test]
fn focus_gate_requires_an_editable_target_and_rejects_composing_focus_changes() {
    let target = FocusTarget::win32(1, 2, 3);
    let changed = FocusTarget::win32(1, 4, 3);

    assert_eq!(
        input_focus_decision(true, Some(target), FocusObservation::Editable(target)),
        InputFocusDecision::Continue(target)
    );
    assert_eq!(
        input_focus_decision(true, Some(target), FocusObservation::Editable(changed)),
        InputFocusDecision::CancelComposition
    );
    // A held-wide repeat is consumed in Half mode, but composing focus changes
    // must reach the focus cancellation check before the post-focus repeat gate.
    assert!(should_consume_width_repeat(
        Key::Digit(0),
        true,
        true,
        true,
        CharacterWidth::Half,
    ));
    assert_eq!(
        input_focus_decision(false, None, FocusObservation::Ineligible(target)),
        InputFocusDecision::PassThrough
    );
    assert_eq!(
        input_focus_decision(false, None, FocusObservation::Editable(target)),
        InputFocusDecision::Continue(target)
    );
}

#[test]
fn full_width_fallback_only_widens_direct_ascii_after_engine_pass_through() {
    let dictionary = Dictionary::from_json_str(r#"{"chardefs":{"a":["啊"]}}"#)
        .expect("test dictionary should be valid");
    let mut engine = Engine::new(dictionary);
    engine.set_enabled(true);

    assert_eq!(
        process_with_width_fallback(
            &mut engine,
            Key::Character('a'),
            CharacterWidth::Full,
            Some('a'),
        ),
        (Action::Updated, false)
    );
    assert_eq!(
        process_with_width_fallback(&mut engine, Key::Digit(0), CharacterWidth::Full, Some('0'),),
        (Action::Commit("啊".to_owned()), false)
    );

    assert_eq!(
        process_with_width_fallback(
            &mut engine,
            Key::Character('a'),
            CharacterWidth::Full,
            Some('a'),
        ),
        (Action::Updated, false)
    );
    assert_eq!(
        process_with_width_fallback(&mut engine, Key::Enter, CharacterWidth::Full, None,),
        (Action::Commit("a".to_owned()), false)
    );

    let mut command_engine = Engine::new(
        Dictionary::from_json_str(r#"{"chardefs":{}}"#).expect("empty dictionary should be valid"),
    );
    command_engine.set_enabled(true);
    for character in [',', ',', ','] {
        assert_eq!(
            process_with_width_fallback(
                &mut command_engine,
                Key::Character(character),
                CharacterWidth::Full,
                Some(character),
            ),
            (Action::Updated, false)
        );
    }
    assert_eq!(
        process_with_width_fallback(
            &mut command_engine,
            Key::Character('s'),
            CharacterWidth::Full,
            Some('s'),
        ),
        (
            Action::Command(liuflow::core::engine::Command::ShortWindow),
            false
        )
    );

    let mut phonetic_engine = Engine::new(
        Dictionary::from_json_str(r#"{"chardefs":{}}"#).expect("empty dictionary should be valid"),
    );
    phonetic_engine.set_enabled(true);
    phonetic_engine.set_pinyin_dictionary(Some(
        PinyinDictionary::from_text("VERSION_0.01\nz o 6\nㄈ ㄟ ˊ\nzo6 肥\n")
            .expect("pinyin test data should be valid"),
    ));
    for character in ['\'', ';', 'a'] {
        assert_eq!(
            process_with_width_fallback(
                &mut phonetic_engine,
                Key::Character(character),
                CharacterWidth::Full,
                Some(character),
            ),
            (Action::Updated, false)
        );
    }
    assert_eq!(
        phonetic_engine.query_kind(),
        liuflow::core::engine::QueryKind::Zhuyin
    );
    assert_eq!(phonetic_engine.code(), Some("';a"));

    let mut english_engine = Engine::new(
        Dictionary::from_json_str(r#"{"chardefs":{}}"#).expect("empty dictionary should be valid"),
    );
    english_engine.set_enabled(true);
    let _discarded_raw_code = english_engine.toggle_mode();
    assert_eq!(
        process_with_width_fallback(
            &mut english_engine,
            Key::Character('a'),
            CharacterWidth::Full,
            Some('a'),
        ),
        (Action::Commit("ａ".to_owned()), true)
    );
}

#[test]
fn typing_sound_helper_tracks_only_physical_transitions_and_suppresses_repeats() {
    let mut queue = KeySoundQueue::default();
    let mut warning = None;
    let mut messages = Vec::new();
    let mut post = |_, message| {
        messages.push(message);
        Ok(())
    };

    assert!(!observe_typing_sound_event(
        &mut queue,
        &mut warning,
        KeyboardEventOrigin::Physical,
        65,
        true,
        true,
        30,
        0,
        &mut post,
    ));
    assert!(!observe_typing_sound_event(
        &mut queue,
        &mut warning,
        KeyboardEventOrigin::Physical,
        65,
        true,
        true,
        30,
        0,
        &mut post,
    ));
    assert!(!observe_typing_sound_event(
        &mut queue,
        &mut warning,
        KeyboardEventOrigin::ForeignInjected,
        65,
        false,
        true,
        30,
        0,
        &mut post,
    ));
    assert!(!observe_typing_sound_event(
        &mut queue,
        &mut warning,
        KeyboardEventOrigin::LiuFlowInjected,
        65,
        false,
        true,
        30,
        0,
        &mut post,
    ));
    assert!(!observe_typing_sound_event(
        &mut queue,
        &mut warning,
        KeyboardEventOrigin::Physical,
        65,
        true,
        true,
        30,
        0,
        &mut post,
    ));
    assert!(queue.take_requested());

    assert!(!observe_typing_sound_event(
        &mut queue,
        &mut warning,
        KeyboardEventOrigin::Physical,
        65,
        true,
        true,
        30,
        0,
        &mut post,
    ));
    assert!(!observe_typing_sound_event(
        &mut queue,
        &mut warning,
        KeyboardEventOrigin::Physical,
        65,
        false,
        true,
        30,
        0,
        &mut post,
    ));
    assert!(!observe_typing_sound_event(
        &mut queue,
        &mut warning,
        KeyboardEventOrigin::Physical,
        65,
        true,
        true,
        30,
        0,
        &mut post,
    ));
    assert_eq!(messages, [WM_TYPING_SOUND, WM_TYPING_SOUND]);
    assert_eq!(warning, None);
}

#[test]
fn typing_sound_post_failure_clears_request_and_next_key_can_retry() {
    let mut queue = KeySoundQueue::default();
    let mut warning = None;

    assert!(observe_typing_sound_event(
        &mut queue,
        &mut warning,
        KeyboardEventOrigin::Physical,
        65,
        true,
        true,
        30,
        0,
        |_, _| Err(123),
    ));
    assert!(!queue.take_requested());
    assert!(
        warning
            .as_deref()
            .is_some_and(|message| message.contains("123"))
    );

    let mut retried = Vec::new();
    assert!(!observe_typing_sound_event(
        &mut queue,
        &mut warning,
        KeyboardEventOrigin::Physical,
        66,
        true,
        true,
        30,
        0,
        |_, message| {
            retried.push(message);
            Ok(())
        },
    ));
    assert_eq!(retried, [WM_TYPING_SOUND]);
    assert!(queue.take_requested());
}

#[test]
fn disabled_sound_tracks_held_physical_key_without_audible_repeat_on_enable() {
    let mut queue = KeySoundQueue::default();
    let mut warning = None;
    let mut posts = 0;

    assert!(!observe_typing_sound_event(
        &mut queue,
        &mut warning,
        KeyboardEventOrigin::Physical,
        65,
        true,
        false,
        30,
        0,
        |_, _| {
            posts += 1;
            Ok(())
        },
    ));
    assert!(!observe_typing_sound_event(
        &mut queue,
        &mut warning,
        KeyboardEventOrigin::Physical,
        65,
        true,
        true,
        30,
        0,
        |_, _| {
            posts += 1;
            Ok(())
        },
    ));
    assert_eq!(posts, 0);
    assert!(!queue.take_requested());
}
