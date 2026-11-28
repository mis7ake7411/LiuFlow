use std::ptr::null;

use windows_sys::Win32::{
    Foundation::{GetLastError, HWND, LPARAM, LRESULT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Input::KeyboardAndMouse::VK_SPACE,
        WindowsAndMessaging::{
            CallNextHookEx, GetForegroundWindow, HHOOK, KBDLLHOOKSTRUCT, PostMessageW,
            SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP,
            WM_SYSKEYDOWN, WM_SYSKEYUP,
        },
    },
};

use liuflow::core::engine::{Action, Engine, Key, Mode};

use super::{
    input::keyboard::{
        CtrlSpaceAction, is_modifier_key, is_plain_ctrl_space, key_modifiers,
        keyboard_event_origin, map_key, modifier_breaks_game_mode_command, normalize_virtual_key,
        physical_modifier_snapshot, reconcile_modifier_state, should_consume_swallowed_repeat,
    },
    input::{
        focus::{
            FocusObservation, FocusTarget, current_focus_observation, current_focus_target,
            focus_observation_matches,
        },
        game_mode::mode_switch_allowed,
    },
    runtime::{RUNTIME, WM_REFRESH, WM_RUN_COMMAND, WM_SET_GAME_MODE, command_message_id},
};

pub(super) fn install() -> Result<HHOOK, u32> {
    let module = unsafe { GetModuleHandleW(null()) };
    let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), module, 0) };
    if hook == 0 {
        Err(unsafe { GetLastError() })
    } else {
        Ok(hook)
    }
}

pub(super) fn uninstall(hook: HHOOK) {
    if hook != 0 {
        unsafe { UnhookWindowsHookEx(hook) };
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CtrlSpaceModeSwitchOutcome {
    Toggled,
    CancelledComposition,
}

fn apply_ctrl_space_mode_switch(
    engine: &mut Engine,
    expected_target: Option<FocusTarget>,
    current_target: Option<FocusTarget>,
) -> CtrlSpaceModeSwitchOutcome {
    if shift_toggle_decision(engine.code().is_some(), expected_target, current_target)
        == ShiftToggleDecision::CancelComposition
    {
        let enabled = engine.enabled();
        engine.set_enabled(enabled);
        return CtrlSpaceModeSwitchOutcome::CancelledComposition;
    }

    let _discarded_raw_code = engine.toggle_mode();
    CtrlSpaceModeSwitchOutcome::Toggled
}

unsafe extern "system" fn keyboard_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code < 0 || lparam == 0 {
        return unsafe { CallNextHookEx(0, code, wparam, lparam) };
    }
    let event = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
    let event_origin = keyboard_event_origin(event.dwExtraInfo, event.flags);
    if event_origin.resets_game_mode_recognizer() {
        RUNTIME.with(|state| {
            if let Some(runtime) = state.borrow_mut().as_mut() {
                runtime.game_mode_commands.reset();
            }
        });
    }
    if event_origin.bypasses_engine() {
        return unsafe { CallNextHookEx(0, code, wparam, lparam) };
    }

    let key_message = wparam as u32;
    let is_down = matches!(key_message, WM_KEYDOWN | WM_SYSKEYDOWN);
    let is_up = matches!(key_message, WM_KEYUP | WM_SYSKEYUP);
    if !is_down && !is_up {
        return unsafe { CallNextHookEx(0, code, wparam, lparam) };
    }

    let virtual_key = normalize_virtual_key(event.vkCode, event.scanCode);
    let vk = virtual_key as usize;
    if vk >= 256 {
        return unsafe { CallNextHookEx(0, code, wparam, lparam) };
    }
    let modifier_event = is_modifier_key(virtual_key).then_some(virtual_key as u16);
    RUNTIME.with(|state| {
        if let Some(runtime) = state.borrow_mut().as_mut() {
            let snapshot = physical_modifier_snapshot(modifier_event);
            reconcile_modifier_state(
                &mut runtime.shift_taps,
                &mut runtime.modifier_keys_down,
                &snapshot,
                modifier_event,
            );
            if let Some(modifier) = modifier_event {
                let shift_tap = runtime.shift_taps.update(
                    modifier,
                    is_down,
                    event.time,
                    &mut runtime.modifier_keys_down,
                );
                if modifier_breaks_game_mode_command(modifier) {
                    runtime.game_mode_commands.reset();
                }
                if runtime.game_mode {
                    runtime.shift_taps.invalidate_pending();
                }
                if shift_tap
                    && mode_switch_allowed(runtime.engine.enabled(), runtime.game_mode)
                    && runtime.mode_switch.shift_enabled()
                {
                    toggle_mode_from_shift(runtime);
                }
            }
        }
    });
    if modifier_event.is_some() {
        return unsafe { CallNextHookEx(0, code, wparam, lparam) };
    }

    let game_mode_result = RUNTIME.with(|state| {
        let mut binding = state.borrow_mut();
        let Some(runtime) = binding.as_mut() else {
            return None;
        };
        if !runtime.game_mode {
            return None;
        }

        if is_up {
            runtime.game_mode_commands.release_key(virtual_key as u16);
            let swallowed_command_key = runtime.command_key_repeat.release(vk);
            let swallowed = runtime.swallowed_keys[vk] || swallowed_command_key;
            runtime.swallowed_keys[vk] = false;
            Some(swallowed)
        } else {
            let key = map_key(virtual_key, event.flags, &runtime.modifier_keys_down);
            let modifiers = key_modifiers(virtual_key, event.flags, &runtime.modifier_keys_down);
            let shortcut_modifiers_clear =
                !modifiers.control && !modifiers.alt && !modifiers.windows;
            let foreground = unsafe { GetForegroundWindow() };
            if event_origin.can_feed_game_mode_recognizer()
                && runtime.game_mode_commands.observe_unlock_keydown(
                    foreground,
                    virtual_key as u16,
                    key,
                    shortcut_modifiers_clear,
                )
            {
                post_game_mode_change(runtime, false);
            }
            Some(false)
        }
    });
    if let Some(swallowed) = game_mode_result {
        return if swallowed {
            1
        } else {
            unsafe { CallNextHookEx(0, code, wparam, lparam) }
        };
    }

    RUNTIME.with(|state| {
        if let Some(runtime) = state.borrow_mut().as_mut() {
            runtime.shift_taps.invalidate_pending();
        }
    });

    if virtual_key as u16 == VK_SPACE {
        let ctrl_space_action = RUNTIME.with(|state| {
            let mut binding = state.borrow_mut();
            let Some(runtime) = binding.as_mut() else {
                return CtrlSpaceAction::PassThrough;
            };
            let modifiers = key_modifiers(virtual_key, event.flags, &runtime.modifier_keys_down);
            let shortcut_enabled = runtime.engine.enabled()
                && mode_switch_allowed(runtime.engine.enabled(), runtime.game_mode)
                && runtime.mode_switch == super::runtime::ModeSwitchShortcut::CtrlSpace;
            let action = runtime.ctrl_space_keys.update(
                is_down,
                shortcut_enabled,
                is_plain_ctrl_space(modifiers),
            );
            if action == CtrlSpaceAction::ToggleMode {
                toggle_mode_from_ctrl_space(runtime);
            }
            action
        });
        match ctrl_space_action {
            CtrlSpaceAction::ToggleMode | CtrlSpaceAction::Consume => return 1,
            CtrlSpaceAction::PassThrough => {}
        }
    }

    if is_up {
        let swallowed = RUNTIME.with(|state| {
            let mut binding = state.borrow_mut();
            let Some(runtime) = binding.as_mut() else {
                return false;
            };
            runtime.game_mode_commands.release_key(virtual_key as u16);
            let swallowed_command_key = runtime.command_key_repeat.release(vk);
            let swallowed = runtime.swallowed_keys[vk] || swallowed_command_key;
            runtime.swallowed_keys[vk] = false;
            swallowed
        });
        if swallowed {
            return 1;
        }
        return unsafe { CallNextHookEx(0, code, wparam, lparam) };
    }

    let mut result = 0isize;
    RUNTIME.with(|state| {
        let mut state = state.borrow_mut();
        let Some(runtime) = state.as_mut() else {
            return;
        };
        if runtime.command_key_repeat.swallows_keydown(vk) {
            result = 1;
            return;
        }
        if !runtime.engine.enabled() {
            runtime.game_mode_commands.reset();
            return;
        }

        let was_swallowed = runtime.swallowed_keys[vk];
        let key = map_key(virtual_key, event.flags, &runtime.modifier_keys_down);
        let composing = runtime.engine.code().is_some();
        if !composing && should_consume_swallowed_repeat(key, was_swallowed, composing) {
            result = 1;
            return;
        }
        let focus_observation = (matches!(key, Key::Character(_))
            || (composing && !matches!(key, Key::Shortcut)))
        .then(current_focus_observation);

        if matches!(key, Key::Character(_))
            && runtime
                .focus_passthrough
                .must_pass_through(focus_observation.expect("character needs focus state"))
        {
            runtime.game_mode_commands.reset();
            return;
        }

        if composing {
            if !matches!(key, Key::Shortcut) {
                let observation = focus_observation.expect("composing key needs focus state");
                if !focus_observation_matches(observation, runtime.target) {
                    runtime.engine.set_enabled(true);
                    runtime.target = None;
                    runtime.status = "組字已取消：前景視窗或焦點已變更。".to_owned();
                    runtime.game_mode_commands.reset();
                    if matches!(key, Key::Character(_)) && !was_swallowed {
                        remember_focus_passthrough(runtime, observation);
                    }
                    unsafe { PostMessageW(runtime.main_window, WM_REFRESH, 0, 0) };
                    result = if was_swallowed { 1 } else { 0 };
                    return;
                }
            }
        } else if matches!(key, Key::Character(_)) {
            let observation = focus_observation.expect("character needs focus state");
            let Some(target) = observation.editable_target() else {
                remember_focus_passthrough(runtime, observation);
                runtime.game_mode_commands.reset();
                return;
            };
            runtime.target = Some(target);
        } else {
            runtime.game_mode_commands.reset();
            return;
        }

        if should_consume_swallowed_repeat(key, was_swallowed, composing) {
            result = 1;
            return;
        }

        let action = runtime.engine.process(key);
        match action {
            Action::PassThrough => {
                runtime.game_mode_commands.reset();
                if was_swallowed {
                    result = 1;
                }
            }
            Action::Updated => {
                runtime.swallowed_keys[vk] = true;
                result = 1;
                if event_origin.can_feed_game_mode_recognizer()
                    && runtime.game_mode_commands.is_lock_pending()
                {
                    if runtime.engine.enabled() && runtime.engine.mode() == Mode::Chinese {
                        let foreground = unsafe { GetForegroundWindow() };
                        if runtime.game_mode_commands.observe_lock_suffix_keydown(
                            foreground,
                            focus_observation.and_then(FocusObservation::editable_target),
                            virtual_key as u16,
                            key,
                            true,
                        ) {
                            post_game_mode_change(runtime, true);
                        }
                    } else {
                        runtime.game_mode_commands.reset();
                    }
                }
            }
            Action::Cancelled => {
                runtime.game_mode_commands.reset();
                runtime.swallowed_keys[vk] = true;
                runtime.target = None;
                result = 1;
            }
            Action::CancelledPassThrough => {
                runtime.game_mode_commands.reset();
                runtime.target = None;
                result = if was_swallowed { 1 } else { 0 };
            }
            Action::Commit(text) => {
                runtime.game_mode_commands.reset();
                runtime.swallowed_keys[vk] = true;
                let target = runtime.target.take();
                match target {
                    Some(target) if current_focus_target() == Some(target) => {
                        super::runtime::enqueue_commit(runtime, target, text, "送字已排程。");
                    }
                    _ => {
                        runtime.status = "送字前焦點已變更，已取消且未重送。".to_owned();
                    }
                }
                result = 1;
            }
            Action::Command(command) => {
                runtime.game_mode_commands.reset();
                runtime.swallowed_keys[vk] = true;
                runtime.command_key_repeat.begin(vk);
                let command_focus = runtime.target;
                runtime.target = None;
                if command == liuflow::core::engine::Command::LongWindow
                    && event_origin.can_feed_game_mode_recognizer()
                {
                    let foreground = unsafe { GetForegroundWindow() };
                    runtime.game_mode_commands.begin_lock_suffix(
                        foreground,
                        command_focus,
                        key,
                        virtual_key as u16,
                    );
                }
                let posted = unsafe {
                    PostMessageW(
                        runtime.main_window,
                        WM_RUN_COMMAND,
                        command_message_id(command),
                        0,
                    )
                };
                if posted == 0 {
                    let error = unsafe { GetLastError() };
                    runtime.status =
                        format!("快速命令無法排入執行（Windows 錯誤碼 {error}）；命令文字未送出。");
                }
                result = 1;
            }
        }
        unsafe { PostMessageW(runtime.main_window, WM_REFRESH, 0, 0) };
    });

    if result == 0 {
        unsafe { CallNextHookEx(0, code, wparam, lparam) }
    } else {
        result
    }
}

fn post_game_mode_change(runtime: &mut super::runtime::Runtime, locked: bool) {
    let posted = unsafe {
        PostMessageW(
            runtime.main_window,
            WM_SET_GAME_MODE,
            usize::from(locked),
            0,
        )
    };
    if posted == 0 {
        let error = unsafe { GetLastError() };
        runtime.status = format!("遊戲模式切換無法排入執行（Windows 錯誤碼 {error}）。");
        unsafe { PostMessageW(runtime.main_window, WM_REFRESH, 0, 0) };
    }
}

fn remember_focus_passthrough(
    runtime: &mut super::runtime::Runtime,
    observation: FocusObservation,
) {
    let changed = runtime
        .focus_passthrough
        .block_after_passthrough(observation);
    if changed
        && matches!(
            observation,
            FocusObservation::Unavailable { .. } | FocusObservation::Timeout { .. }
        )
    {
        runtime.status = "焦點探測逾時或不可用；字元已交由前景程式。".to_owned();
        unsafe { PostMessageW(runtime.main_window, WM_REFRESH, 0, 0) };
    }
}

fn toggle_mode_from_shift(runtime: &mut super::runtime::Runtime) {
    runtime.game_mode_commands.reset();
    let composing = runtime.engine.code().is_some();
    let current_target = current_focus_target();
    if shift_toggle_decision(composing, runtime.target, current_target)
        == ShiftToggleDecision::CancelComposition
    {
        runtime.engine.set_enabled(true);
        runtime.target = None;
        runtime.status = "組字已取消：前景視窗或焦點已變更，未切換模式。".to_owned();
        unsafe { PostMessageW(runtime.main_window, WM_REFRESH, 0, 0) };
        return;
    }

    let original_target = runtime.target;
    let raw_code = runtime.engine.toggle_mode();
    runtime.target = None;
    runtime.focus_passthrough.reset();

    if let Some(raw_code) = raw_code {
        let target = original_target.filter(|target| current_focus_target() == Some(*target));
        if let Some(target) = target {
            super::runtime::enqueue_commit(
                runtime,
                target,
                raw_code,
                "已切換至英文模式，原碼送字已排程。",
            );
        } else {
            runtime.status = "組字已取消：前景視窗或焦點已變更，未送出原碼。".to_owned();
        }
    } else {
        runtime.status = match runtime.engine.mode() {
            liuflow::core::engine::Mode::Chinese => "已切換至中文模式。".to_owned(),
            liuflow::core::engine::Mode::English => "已切換至英文模式。".to_owned(),
        };
    }

    unsafe { PostMessageW(runtime.main_window, WM_REFRESH, 0, 0) };
}

fn toggle_mode_from_ctrl_space(runtime: &mut super::runtime::Runtime) {
    runtime.game_mode_commands.reset();
    let current_target = current_focus_target();
    let outcome = apply_ctrl_space_mode_switch(&mut runtime.engine, runtime.target, current_target);
    runtime.target = None;
    super::runtime::clear_pending_commits(runtime);
    if outcome == CtrlSpaceModeSwitchOutcome::Toggled {
        runtime.focus_passthrough.reset();
    }
    runtime.status = match outcome {
        CtrlSpaceModeSwitchOutcome::Toggled => match runtime.engine.mode() {
            Mode::Chinese => "已切換至中文模式。".to_owned(),
            Mode::English => "已切換至英文模式。".to_owned(),
        },
        CtrlSpaceModeSwitchOutcome::CancelledComposition => {
            "組字已取消：前景視窗或焦點已變更，未切換模式。".to_owned()
        }
    };
    unsafe { PostMessageW(runtime.main_window, WM_REFRESH, 0, 0) };
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ShiftToggleDecision {
    ToggleMode,
    CancelComposition,
}

fn shift_toggle_decision(
    composing: bool,
    expected_target: Option<FocusTarget>,
    current_target: Option<FocusTarget>,
) -> ShiftToggleDecision {
    if composing
        && !matches!((expected_target, current_target), (Some(expected), Some(current)) if expected == current)
    {
        ShiftToggleDecision::CancelComposition
    } else {
        ShiftToggleDecision::ToggleMode
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use liuflow::core::dictionary::Dictionary;

    #[test]
    fn shift_tap_with_changed_composition_focus_cancels_without_switching_mode() {
        let target = FocusTarget {
            foreground: 1,
            focus: 2,
            process_id: 3,
            uia_token: None,
        };
        let changed = FocusTarget { focus: 4, ..target };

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
        let target = FocusTarget {
            foreground: 1,
            focus: 2,
            process_id: 3,
            uia_token: None,
        };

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
        let target = FocusTarget {
            foreground: 1,
            focus: 2,
            process_id: 3,
            uia_token: None,
        };
        let changed_target = FocusTarget { focus: 4, ..target };

        assert_eq!(
            apply_ctrl_space_mode_switch(&mut engine, Some(target), Some(changed_target)),
            CtrlSpaceModeSwitchOutcome::CancelledComposition
        );
        assert_eq!(engine.mode(), Mode::Chinese);
        assert_eq!(engine.code(), None);
    }
}
