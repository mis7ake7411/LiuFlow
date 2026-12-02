use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_DELETE, VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_LMENU, VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR,
    VK_RETURN, VK_RIGHT, VK_RMENU, VK_RWIN, VK_SPACE, VK_TAB, VK_UP,
};

use crate::platform::windows::input::{
    compatibility as input_compatibility,
    keyboard::{KeyModifiers, is_modifier_key},
};

use super::{ModeSwitchShortcut, Runtime, clear_pending_commits};

pub(in crate::platform::windows) fn apply_preference_with_guards(
    preference_enabled: bool,
    engine_enabled: bool,
    keyboard_hook_installed: bool,
    focus_hook_installed: bool,
    mut mouse_observer_is_healthy: impl FnMut() -> bool,
    mut set_enabled: impl FnMut(bool),
) -> bool {
    if !preference_enabled
        || !engine_enabled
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

pub(in crate::platform::windows) fn should_bypass_unavailable_input(
    preference_enabled: bool,
    engine_enabled: bool,
    compatibility_active: bool,
) -> bool {
    preference_enabled && engine_enabled && !compatibility_active
}

pub(in crate::platform::windows) fn selection_conversion_allowed(
    compatibility_active: bool,
    target: Option<super::FocusTarget>,
) -> bool {
    !compatibility_active && target.is_none_or(|target| target.compatibility_epoch().is_none())
}

fn retain_current_targets<T>(
    queue: &mut super::super::commit_queue::PendingCommitQueue<T>,
    current_epoch: Option<u64>,
    target_epoch: impl Fn(&T) -> Option<u64>,
) -> usize {
    queue.retain_targets(|target| target_epoch_is_current(target_epoch(target), current_epoch))
}

pub(in crate::platform::windows) fn should_invalidate_keyboard_event(
    compatibility_active: bool,
    is_down: bool,
    virtual_key: u32,
    modifiers: KeyModifiers,
    mode_switch: ModeSwitchShortcut,
) -> bool {
    if !compatibility_active || !is_down {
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
    compatibility_active: bool,
    is_down: bool,
    virtual_key: u32,
    modifiers: KeyModifiers,
) -> bool {
    if !should_invalidate_keyboard_event(
        compatibility_active,
        is_down,
        virtual_key,
        modifiers,
        runtime.mode_switch,
    ) {
        return false;
    }

    input_compatibility::record_activity();
    cancel_navigation_state(runtime, input_compatibility::capture_epoch())
}

pub(super) fn cancel_navigation_state(runtime: &mut Runtime, current_epoch: Option<u64>) -> bool {
    let had_manual_target = runtime
        .target
        .is_some_and(|target| target.compatibility_epoch().is_some());
    let had_untracked_composition = runtime.target.is_none() && runtime.engine.code().is_some();
    let changed = synchronize_epoch_for(runtime, current_epoch);
    if had_manual_target || had_untracked_composition {
        let enabled = runtime.engine.enabled();
        runtime.engine.set_enabled(enabled);
        runtime.target = None;
        runtime.selected_text.cancel();
    }
    runtime.status = "目標程式正在導覽；相容組字與待送內容已取消。".to_owned();
    changed || had_manual_target || had_untracked_composition
}

pub(in crate::platform::windows) fn short_status(
    preference_enabled: bool,
    engine_enabled: bool,
    compatibility_active: bool,
) -> &'static str {
    if !preference_enabled {
        "關閉"
    } else if !engine_enabled {
        "待啟用"
    } else if compatibility_active {
        "已啟用"
    } else {
        "監測不可用"
    }
}

pub(in crate::platform::windows) fn status_label(
    preference_enabled: bool,
    engine_enabled: bool,
    compatibility_active: bool,
) -> String {
    let state = if preference_enabled && !engine_enabled {
        "已設定，待啟用"
    } else {
        short_status(preference_enabled, engine_enabled, compatibility_active)
    };
    let first_line = format!("相容輸入：{state}");
    if preference_enabled {
        format!("{first_line}\n未知欄位無法辨識密碼／唯讀；選取轉換停用")
    } else {
        first_line
    }
}

pub(in crate::platform::windows) fn toggle_preference_state(runtime: &mut Runtime) {
    runtime.compatibility_input = !runtime.compatibility_input;
    let enabled = runtime.engine.enabled();
    runtime.engine.set_enabled(enabled);
    runtime.target = None;
    runtime.focus_passthrough.reset();
    clear_pending_commits(runtime);
    runtime.game_mode_commands.reset();
    runtime.shift_taps.invalidate_pending();
}

pub(in crate::platform::windows) fn apply_preference(runtime: &mut Runtime) -> bool {
    let active = apply_preference_with_guards(
        runtime.compatibility_input,
        runtime.engine.enabled(),
        runtime.hook != 0,
        runtime.focus_event_hook.is_installed(),
        || runtime.selected_text.mouse_observer_is_healthy(),
        input_compatibility::set_enabled,
    );
    synchronize_epoch(runtime);
    active && input_compatibility::is_enabled()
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
    changed || stale_target || removed > 0 || cancelled_active
}

#[cfg(test)]
mod tests;
