use std::cell::Cell;

use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_BACK, VK_DELETE, VK_DOWN, VK_END, VK_HOME, VK_LMENU, VK_LWIN, VK_NEXT, VK_PRIOR, VK_RETURN,
    VK_RIGHT, VK_SPACE, VK_TAB, VK_UP,
};

use super::*;

#[test]
fn activation_requires_all_hooks_and_the_same_healthy_mouse_observer() {
    let mut transitions = Vec::new();
    assert!(apply_preference_with_guards(
        true,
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
        assert!(!apply_preference_with_guards(
            true,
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
    assert!(!apply_preference_with_guards(
        true,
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
fn activation_fails_closed_when_the_mouse_observer_is_already_unhealthy() {
    let mut transitions = Vec::new();

    assert!(!apply_preference_with_guards(
        true,
        true,
        true,
        true,
        || false,
        |enabled| transitions.push(enabled),
    ));

    assert_eq!(transitions, [false]);
}

#[test]
fn applying_a_disabled_preference_turns_monitoring_off_without_checking_observers() {
    let observer_check_called = Cell::new(false);
    let mut transitions = Vec::new();

    assert!(!apply_preference_with_guards(
        false,
        true,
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
fn navigation_and_shortcuts_invalidate_only_an_active_manual_target() {
    let mut modifiers = KeyModifiers::default();
    for key in [
        VK_TAB, VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, VK_HOME, VK_END, VK_PRIOR, VK_NEXT, VK_DELETE,
    ] {
        assert!(should_invalidate_keyboard_event(
            true,
            true,
            key as u32,
            modifiers,
            ModeSwitchShortcut::ShiftTap,
        ));
        assert!(!should_invalidate_keyboard_event(
            false,
            true,
            key as u32,
            modifiers,
            ModeSwitchShortcut::ShiftTap,
        ));
    }

    for key in [VK_LMENU, VK_LWIN] {
        assert!(should_invalidate_keyboard_event(
            true,
            true,
            key as u32,
            modifiers,
            ModeSwitchShortcut::ShiftTap,
        ));
    }

    modifiers.control = true;
    assert!(should_invalidate_keyboard_event(
        true,
        true,
        b'A' as u32,
        modifiers,
        ModeSwitchShortcut::ShiftTap,
    ));
    assert!(!should_invalidate_keyboard_event(
        true,
        true,
        VK_SPACE as u32,
        modifiers,
        ModeSwitchShortcut::CtrlSpace,
    ));

    modifiers = KeyModifiers::default();
    modifiers.shift = true;
    assert!(should_invalidate_keyboard_event(
        true,
        true,
        VK_RETURN as u32,
        modifiers,
        ModeSwitchShortcut::ShiftTap,
    ));
    assert!(!should_invalidate_keyboard_event(
        true,
        true,
        VK_SPACE as u32,
        modifiers,
        ModeSwitchShortcut::ShiftTap,
    ));
    assert!(!should_invalidate_keyboard_event(
        true,
        false,
        VK_TAB as u32,
        modifiers,
        ModeSwitchShortcut::ShiftTap,
    ));
    assert!(!should_invalidate_keyboard_event(
        true,
        true,
        VK_BACK as u32,
        KeyModifiers::default(),
        ModeSwitchShortcut::ShiftTap,
    ));
}

#[test]
fn compatibility_label_reports_preference_runtime_and_field_limits() {
    assert_eq!(status_label(false, true, false), "相容輸入：關閉");
    assert_eq!(
        status_label(true, false, false),
        "相容輸入：已設定，待啟用\n未知欄位無法辨識密碼／唯讀；選取轉換停用"
    );
    assert_eq!(
        status_label(true, true, true),
        "相容輸入：已啟用\n未知欄位無法辨識密碼／唯讀；選取轉換停用"
    );
    assert_eq!(
        status_label(true, true, false).lines().next(),
        Some("相容輸入：監測不可用")
    );
    assert_eq!(short_status(true, true, false), "監測不可用");
}

#[test]
fn unavailable_preference_bypasses_input_only_while_engine_is_enabled() {
    assert!(!should_bypass_unavailable_input(false, true, false));
    assert!(!should_bypass_unavailable_input(true, false, false));
    assert!(!should_bypass_unavailable_input(true, true, true));
    assert!(should_bypass_unavailable_input(true, true, false));
}

#[test]
fn selection_commands_require_strict_mode_and_a_strict_target() {
    let strict = crate::platform::windows::input::focus::FocusTarget::win32(1, 2, 3);
    let manual = crate::platform::windows::input::focus::FocusTarget::compatibility(1, 2, 3, 7);

    assert!(selection_conversion_allowed(false, Some(strict)));
    assert!(!selection_conversion_allowed(true, Some(strict)));
    assert!(!selection_conversion_allowed(false, Some(manual)));
    assert!(!selection_conversion_allowed(true, Some(manual)));
    assert!(!selection_conversion_allowed(true, None));
}
