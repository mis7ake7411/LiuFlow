use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_DELETE, VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_LMENU, VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR,
    VK_RETURN, VK_RIGHT, VK_RMENU, VK_RWIN, VK_SPACE, VK_TAB, VK_UP,
};

use crate::platform::windows::input::{
    compatibility as input_compatibility,
    keyboard::{KeyModifiers, is_modifier_key},
};

use super::{ModeSwitchShortcut, Runtime};

pub(in crate::platform::windows) fn apply_monitor_with_guards(
    engine_enabled: bool,
    keyboard_hook_installed: bool,
    focus_hook_installed: bool,
    mut mouse_observer_is_healthy: impl FnMut() -> bool,
    mut set_enabled: impl FnMut(bool),
) -> bool {
    if !engine_enabled
        || !keyboard_hook_installed
        || !focus_hook_installed
        || !mouse_observer_is_healthy()
    {
        set_enabled(false);
        return false;
    }

    set_enabled(true);
    if mouse_observer_is_healthy() {
        true
    } else {
        set_enabled(false);
        false
    }
}

pub(in crate::platform::windows) fn target_epoch_is_current(
    target_epoch: Option<u64>,
    current_epoch: Option<u64>,
) -> bool {
    target_epoch.is_none_or(|epoch| current_epoch == Some(epoch))
}

pub(in crate::platform::windows) fn epoch_changed(
    observed_epoch: Option<u64>,
    current_epoch: Option<u64>,
) -> bool {
    observed_epoch != current_epoch
}

pub(in crate::platform::windows) fn selection_conversion_allowed(
    target: Option<super::FocusTarget>,
) -> bool {
    target.is_some_and(|target| target.compatibility_epoch().is_none())
}

fn retain_current_targets<T>(
    queue: &mut super::super::commit_queue::PendingCommitQueue<T>,
    current_epoch: Option<u64>,
    target_epoch: impl Fn(&T) -> Option<u64>,
) -> usize {
    queue.retain_targets(|target| target_epoch_is_current(target_epoch(target), current_epoch))
}

pub(in crate::platform::windows) fn should_invalidate_keyboard_event(
    is_down: bool,
    virtual_key: u32,
    modifiers: KeyModifiers,
    mode_switch: ModeSwitchShortcut,
) -> bool {
    if !is_down {
        return false;
    }

    let key = virtual_key as u16;
    if matches!(
        key,
        VK_TAB
            | VK_LEFT
            | VK_RIGHT
            | VK_UP
            | VK_DOWN
            | VK_HOME
            | VK_END
            | VK_PRIOR
            | VK_NEXT
            | VK_DELETE
    ) {
        return true;
    }
    if matches!(key, VK_MENU | VK_LMENU | VK_RMENU | VK_LWIN | VK_RWIN) {
        return true;
    }
    if is_modifier_key(virtual_key) {
        return false;
    }
    if key == VK_RETURN && modifiers.shift {
        return true;
    }

    let has_shortcut_modifier = modifiers.control || modifiers.alt || modifiers.windows;
    if !has_shortcut_modifier {
        return false;
    }

    let is_configured_ctrl_space = key == VK_SPACE
        && mode_switch == ModeSwitchShortcut::CtrlSpace
        && modifiers.control
        && !modifiers.shift
        && !modifiers.alt
        && !modifiers.windows;
    !is_configured_ctrl_space
}

pub(in crate::platform::windows) fn cancel_for_navigation(
    runtime: &mut Runtime,
    is_down: bool,
    virtual_key: u32,
    modifiers: KeyModifiers,
) -> bool {
    if !should_invalidate_keyboard_event(is_down, virtual_key, modifiers, runtime.mode_switch) {
        return false;
    }

    if input_compatibility::is_enabled() {
        input_compatibility::record_activity();
    }
    cancel_navigation_state(runtime, input_compatibility::capture_epoch())
}

pub(super) fn cancel_navigation_state(runtime: &mut Runtime, current_epoch: Option<u64>) -> bool {
    let had_fallback_target = runtime
        .target
        .is_some_and(|target| target.compatibility_epoch().is_some());
    let removed_fallback = runtime
        .pending_commits
        .retain_targets(|target| target.compatibility_epoch().is_none());
    let cancelled_fallback_send = runtime
        .send_queue
        .retain_target(|target| target.compatibility_epoch().is_none());
    synchronize_epoch_for(runtime, current_epoch);
    if had_fallback_target {
        if runtime.target.is_some() {
            let enabled = runtime.engine.enabled();
            runtime.engine.set_enabled(enabled);
            runtime.target = None;
        }
        runtime.selected_text.cancel();
    }
    if had_fallback_target || removed_fallback > 0 || cancelled_fallback_send {
        runtime.status = if had_fallback_target {
            "自訂欄位焦點已變更；該欄位的組字與待送文字已取消。".to_owned()
        } else {
            "焦點已變更；自訂欄位的待送文字已取消。".to_owned()
        };
    }
    removed_fallback > 0 || had_fallback_target || cancelled_fallback_send
}

pub(in crate::platform::windows) fn update_guard_monitor(runtime: &mut Runtime) -> bool {
    let active = apply_monitor_with_guards(
        runtime.engine.enabled(),
        runtime.hook != 0,
        runtime.focus_event_hook.is_installed(),
        || runtime.selected_text.mouse_observer_is_healthy(),
        input_compatibility::set_enabled,
    );
    synchronize_epoch(runtime);
    active && input_compatibility::is_enabled()
}

pub(super) fn guard_warning(engine_enabled: bool, guard_active: bool) -> Option<&'static str> {
    (engine_enabled && !guard_active)
        .then_some("無法確認自訂欄位的焦點，只能在可辨識的文字欄位組字。")
}

pub(in crate::platform::windows) fn disable(runtime: &mut Runtime) {
    input_compatibility::set_enabled(false);
    synchronize_epoch(runtime);
}

pub(in crate::platform::windows) fn synchronize_epoch(runtime: &mut Runtime) -> bool {
    let current_epoch = input_compatibility::capture_epoch();
    synchronize_epoch_for(runtime, current_epoch)
}

pub(super) fn synchronize_epoch_for(runtime: &mut Runtime, current_epoch: Option<u64>) -> bool {
    let changed = epoch_changed(runtime.observed_compatibility_epoch, current_epoch);
    if changed {
        runtime.observed_compatibility_epoch = current_epoch;
        runtime.focus_passthrough.reset();
        runtime.shift_taps.invalidate_pending();
        runtime.game_mode_commands.reset();
    }

    let stale_target = runtime.target.is_some_and(|target| {
        !target_epoch_is_current(target.compatibility_epoch(), current_epoch)
    });
    if stale_target {
        let enabled = runtime.engine.enabled();
        runtime.engine.set_enabled(enabled);
        runtime.target = None;
        runtime.shift_taps.invalidate_pending();
        runtime.game_mode_commands.reset();
    }

    let removed = retain_current_targets(&mut runtime.pending_commits, current_epoch, |target| {
        target.compatibility_epoch()
    });
    let cancelled_active = runtime.send_queue.retain_target(|target| {
        target_epoch_is_current(target.compatibility_epoch(), current_epoch)
    });
    stale_target || removed > 0 || cancelled_active
}

#[cfg(test)]
mod tests;
