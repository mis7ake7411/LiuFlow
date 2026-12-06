use std::cell::Cell;

use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_BACK, VK_DELETE, VK_DOWN, VK_END, VK_HOME, VK_LMENU, VK_LWIN, VK_NEXT, VK_PRIOR, VK_RETURN,
    VK_RIGHT, VK_SPACE, VK_TAB, VK_UP,
};

use super::*;

#[test]
fn activation_requires_all_hooks_and_the_same_healthy_mouse_observer() {
    let mut transitions = Vec::new();
    assert!(apply_monitor_with_guards(
        true,
        true,
        true,
        || true,
        |enabled| transitions.push(enabled),
    ));
    assert_eq!(transitions, [true]);

    for (engine, keyboard, focus) in [
        (false, true, true),
        (true, false, true),
        (true, true, false),
    ] {
        let mut transitions = Vec::new();
        assert!(!apply_monitor_with_guards(
            engine,
            keyboard,
            focus,
            || true,
            |enabled| transitions.push(enabled),
        ));
        assert_eq!(transitions, [false]);
    }

    let observer_healthy = Cell::new(true);
    let mut transitions = Vec::new();
    assert!(!apply_monitor_with_guards(
        true,
        true,
        true,
        || observer_healthy.get(),
        |enabled| {
            transitions.push(enabled);
            if enabled {
                observer_healthy.set(false);
            }
        },
    ));
    assert_eq!(transitions, [true, false]);
}

#[test]
fn guard_arms_when_runtime_requirements_are_met_without_user_opt_in() {
    let mut transitions = Vec::new();

    assert!(apply_monitor_with_guards(
        true,
        true,
        true,
        || true,
        |enabled| transitions.push(enabled),
    ));

    assert_eq!(transitions, [true]);
}

#[test]
fn activation_fails_closed_when_the_mouse_observer_is_already_unhealthy() {
    let mut transitions = Vec::new();

    assert!(!apply_monitor_with_guards(
        true,
        true,
        true,
        || false,
        |enabled| transitions.push(enabled),
    ));

    assert_eq!(transitions, [false]);
}

#[test]
fn disabled_engine_turns_monitoring_off_without_checking_observers() {
    let observer_check_called = Cell::new(false);
    let mut transitions = Vec::new();

    assert!(!apply_monitor_with_guards(
        false,
        true,
        true,
        || {
            observer_check_called.set(true);
            true
        },
        |enabled| transitions.push(enabled),
    ));

    assert!(!observer_check_called.get());
    assert_eq!(transitions, [false]);
}

#[test]
fn epoch_matching_keeps_strict_targets_and_rejects_stale_manual_targets() {
    assert!(target_epoch_is_current(None, None));
    assert!(target_epoch_is_current(None, Some(7)));
    assert!(target_epoch_is_current(Some(7), Some(7)));
    assert!(!target_epoch_is_current(Some(6), Some(7)));
    assert!(!target_epoch_is_current(Some(7), None));
}

#[test]
fn delayed_epoch_notification_keeps_a_fresh_target_and_queue_item() {
    assert!(!epoch_changed(Some(8), Some(8)));
    let old = crate::platform::windows::input::focus::FocusTarget::compatibility(1, 2, 3, 7);
    let fresh = crate::platform::windows::input::focus::FocusTarget::compatibility(1, 2, 3, 8);
    let strict = crate::platform::windows::input::focus::FocusTarget::win32(1, 2, 3);
    let mut queue = super::super::super::commit_queue::PendingCommitQueue::default();
    for target in [old, fresh, strict] {
        queue
            .enqueue(
                super::super::super::commit_queue::PendingCommit {
                    target,
                    text: "x".to_owned(),
                },
                || Ok(()),
            )
            .unwrap();
    }

    assert_eq!(
        retain_current_targets(&mut queue, Some(8), |target| target.compatibility_epoch()),
        1
    );
    assert_eq!(queue.pop_front().unwrap().target, fresh);
    assert_eq!(queue.pop_front().unwrap().target, strict);
    assert!(queue.pop_front().is_none());
}

#[test]
fn navigation_and_shortcuts_invalidate_without_target_state() {
    let mut modifiers = KeyModifiers::default();
    for key in [
        VK_TAB, VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, VK_HOME, VK_END, VK_PRIOR, VK_NEXT, VK_DELETE,
    ] {
        assert!(should_invalidate_keyboard_event(
            true,
            key as u32,
            modifiers,
            ModeSwitchShortcut::ShiftTap,
        ));
        assert!(!should_invalidate_keyboard_event(
            false,
            key as u32,
            modifiers,
            ModeSwitchShortcut::ShiftTap,
        ));
    }

    for key in [VK_LMENU, VK_LWIN] {
        assert!(should_invalidate_keyboard_event(
            true,
            key as u32,
            modifiers,
            ModeSwitchShortcut::ShiftTap,
        ));
    }

    modifiers.control = true;
    assert!(should_invalidate_keyboard_event(
        true,
        b'A' as u32,
        modifiers,
        ModeSwitchShortcut::ShiftTap,
    ));
    assert!(!should_invalidate_keyboard_event(
        true,
        VK_SPACE as u32,
        modifiers,
        ModeSwitchShortcut::CtrlSpace,
    ));

    modifiers = KeyModifiers::default();
    modifiers.shift = true;
    assert!(should_invalidate_keyboard_event(
        true,
        VK_RETURN as u32,
        modifiers,
        ModeSwitchShortcut::ShiftTap,
    ));
    assert!(!should_invalidate_keyboard_event(
        true,
        VK_SPACE as u32,
        modifiers,
        ModeSwitchShortcut::ShiftTap,
    ));
    assert!(!should_invalidate_keyboard_event(
        false,
        VK_TAB as u32,
        modifiers,
        ModeSwitchShortcut::ShiftTap,
    ));
    assert!(!should_invalidate_keyboard_event(
        true,
        VK_BACK as u32,
        KeyModifiers::default(),
        ModeSwitchShortcut::ShiftTap,
    ));
}

#[test]
fn guard_warning_only_appears_when_input_is_enabled_and_monitoring_is_unavailable() {
    assert_eq!(guard_warning(false, false), None);
    assert_eq!(guard_warning(true, true), None);
    assert_eq!(
        guard_warning(true, false),
        Some("無法確認自訂欄位的焦點，只能在可辨識的文字欄位組字。")
    );
}

#[test]
fn selection_commands_require_a_confirmed_target_regardless_of_guard_state() {
    let strict = crate::platform::windows::input::focus::FocusTarget::win32(1, 2, 3);
    let manual = crate::platform::windows::input::focus::FocusTarget::compatibility(1, 2, 3, 7);

    assert!(selection_conversion_allowed(Some(strict)));
    assert!(!selection_conversion_allowed(Some(manual)));
    assert!(!selection_conversion_allowed(None));
}
