mod candidate_refresh;
mod game_mode;
mod ordinary_key;

use std::cell::Cell;
use std::ptr::null;

use windows_sys::Win32::{
    Foundation::{GetLastError, LPARAM, LRESULT, WPARAM},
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

use liuflow::core::engine::{Engine, Mode};

use super::{
    input::keyboard::{
        CtrlSpaceAction, CtrlSpaceKeyTracker, KeyboardEventOrigin, ShiftTapTracker,
        is_modifier_key, is_plain_ctrl_space, key_modifiers, keyboard_event_origin,
        modifier_breaks_game_mode_command, normalize_virtual_key, physical_modifier_snapshot,
        reconcile_modifier_state,
    },
    input::{
        exclusions::{ExclusionDecision, current_exclusion_decision},
        focus::{FocusObservation, FocusTarget, current_focus_target},
        game_mode::{GameModeCommandRecognizer, mode_switch_allowed},
    },
    runtime::{RUNTIME, WM_SET_GAME_MODE, WM_TYPING_SOUND, compatibility as runtime_compatibility},
    typing_sound::KeySoundQueue,
};

thread_local! {
    static PENDING_GAME_MODE_RESET: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn request_candidate_refresh(window: windows_sys::Win32::Foundation::HWND) -> bool {
    candidate_refresh::request_candidate_refresh(window)
}

pub(super) fn consume_candidate_refresh() {
    candidate_refresh::consume_candidate_refresh();
}

fn reset_game_mode_state<T>(
    pending: &Cell<bool>,
    state: &std::cell::RefCell<T>,
    reset: impl FnOnce(&mut T),
) -> bool {
    match state.try_borrow_mut() {
        Ok(mut state) => {
            reset(&mut state);
            pending.set(false);
            true
        }
        Err(_) => {
            pending.set(true);
            false
        }
    }
}

fn apply_pending_game_mode_reset<T>(
    pending: &Cell<bool>,
    state: &std::cell::RefCell<T>,
    reset: impl FnOnce(&mut T),
) -> bool {
    pending.get() && reset_game_mode_state(pending, state, reset)
}

fn reset_runtime_game_mode_commands_if_available() {
    PENDING_GAME_MODE_RESET.with(|pending| {
        super::runtime::RUNTIME.with(|state| {
            reset_game_mode_state(pending, state, |binding| {
                if let Some(runtime) = binding.as_mut() {
                    runtime.game_mode_commands.reset();
                }
            });
        });
    });
}

fn apply_deferred_runtime_game_mode_reset() {
    PENDING_GAME_MODE_RESET.with(|pending| {
        if !pending.get() {
            return;
        }
        super::runtime::RUNTIME.with(|state| {
            apply_pending_game_mode_reset(pending, state, |binding| {
                if let Some(runtime) = binding.as_mut() {
                    runtime.game_mode_commands.reset();
                }
            });
        });
    });
}

fn should_cancel_selected_operation(
    origin: KeyboardEventOrigin,
    is_down: bool,
    finishing_key_repeat: bool,
) -> bool {
    is_down
        && !origin.bypasses_engine()
        && !(origin.can_feed_game_mode_recognizer() && finishing_key_repeat)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum InputFocusDecision {
    Continue(FocusTarget),
    PassThrough,
    CancelComposition,
}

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
    candidate_refresh::clear_candidate_refresh();
    PENDING_GAME_MODE_RESET.with(|pending| pending.set(false));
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
        reset_runtime_game_mode_commands_if_available();
    }
    if event_origin.bypasses_engine() {
        return unsafe { CallNextHookEx(0, code, wparam, lparam) };
    }
    apply_deferred_runtime_game_mode_reset();
    let compatibility_changed = RUNTIME.with(|state| {
        state
            .borrow_mut()
            .as_mut()
            .is_some_and(runtime_compatibility::synchronize_epoch)
    });
    if compatibility_changed {
        RUNTIME.with(|state| {
            if let Some(runtime) = state.borrow().as_ref() {
                request_candidate_refresh(runtime.main_window);
            }
        });
    }

    let key_message = wparam as u32;
    let is_down = matches!(key_message, WM_KEYDOWN | WM_SYSKEYDOWN);
    let is_up = matches!(key_message, WM_KEYUP | WM_SYSKEYUP);
    if !is_down && !is_up {
        return unsafe { CallNextHookEx(0, code, wparam, lparam) };
    }

    let virtual_key = normalize_virtual_key(event.vkCode, event.scanCode);
    let vk = virtual_key as usize;
    RUNTIME.with(|state| {
        let mut state = state.borrow_mut();
        let Some(runtime) = state.as_mut() else {
            return false;
        };
        let finishing_key_repeat = runtime.command_key_repeat.swallows_keydown(vk);
        let should_cancel =
            should_cancel_selected_operation(event_origin, is_down, finishing_key_repeat);
        if should_cancel {
            runtime.selected_text.cancel();
        }
        should_cancel
    });
    if vk >= 256 {
        return unsafe { CallNextHookEx(0, code, wparam, lparam) };
    }
    let sound_post_failed = RUNTIME.with(|state| {
        let mut state = state.borrow_mut();
        let Some(runtime) = state.as_mut() else {
            return false;
        };
        let sound_enabled = runtime.engine.enabled() && runtime.typing_sound_enabled;
        observe_typing_sound_event(
            &mut runtime.typing_sound_queue,
            &mut runtime.typing_sound_warning,
            event_origin,
            vk,
            is_down,
            sound_enabled,
            runtime.typing_sound_volume_percent,
            runtime.main_window,
            |window, message| {
                if unsafe { PostMessageW(window, message, 0, 0) } != 0 {
                    Ok(())
                } else {
                    Err(unsafe { GetLastError() })
                }
            },
        )
    });
    if sound_post_failed {
        RUNTIME.with(|state| {
            if let Some(runtime) = state.borrow().as_ref() {
                request_candidate_refresh(runtime.main_window);
            }
        });
    }
    let exclusion_rules = RUNTIME.with(|state| {
        state
            .borrow()
            .as_ref()
            .map(|runtime| runtime.exclusion_rules.clone())
    });
    let Some(exclusion_rules) = exclusion_rules else {
        return unsafe { CallNextHookEx(0, code, wparam, lparam) };
    };
    let exclusion_decision = current_exclusion_decision(&exclusion_rules);
    let excluded = exclusion_decision != ExclusionDecision::Allowed;
    if is_up {
        RUNTIME.with(|state| {
            if let Some(runtime) = state.borrow_mut().as_mut() {
                ordinary_key::clear_full_width_key(&mut runtime.full_width_keys, vk);
            }
        });
    }
    let modifier_event = is_modifier_key(virtual_key).then_some(virtual_key as u16);
    let exclusion_state_changed = RUNTIME.with(|state| {
        if let Some(runtime) = state.borrow_mut().as_mut() {
            let changed = super::runtime::apply_exclusion_decision(runtime, exclusion_decision);
            let snapshot = physical_modifier_snapshot(modifier_event);
            if update_hook_modifiers(
                runtime,
                modifier_event,
                is_down,
                event.time,
                excluded,
                &snapshot,
            ) {
                toggle_mode_from_shift(runtime);
            }
            return changed;
        }
        false
    });
    if exclusion_state_changed {
        RUNTIME.with(|state| {
            if let Some(runtime) = state.borrow().as_ref() {
                request_candidate_refresh(runtime.main_window);
            }
        });
    }
    let navigation_cancelled = RUNTIME.with(|state| {
        let mut state = state.borrow_mut();
        let Some(runtime) = state.as_mut() else {
            return false;
        };
        let modifiers = key_modifiers(virtual_key, event.flags, &runtime.modifier_keys_down);
        runtime_compatibility::cancel_for_navigation(
            runtime,
            super::input::compatibility::is_enabled(),
            is_down,
            virtual_key,
            modifiers,
        )
    });
    if navigation_cancelled {
        RUNTIME.with(|state| {
            if let Some(runtime) = state.borrow().as_ref() {
                request_candidate_refresh(runtime.main_window);
            }
        });
    }
    if modifier_event.is_some() {
        return unsafe { CallNextHookEx(0, code, wparam, lparam) };
    }

    if excluded {
        let consumed = consume_bypassed_key(virtual_key, is_down);
        if !consumed && is_down && exclusion_decision == ExclusionDecision::Unavailable {
            let foreground = unsafe { GetForegroundWindow() };
            RUNTIME.with(|state| {
                if let Some(runtime) = state.borrow_mut().as_mut() {
                    remember_focus_passthrough(
                        runtime,
                        FocusObservation::Unavailable { foreground },
                        event.time,
                    );
                }
            });
        }
        return if consumed {
            1
        } else {
            unsafe { CallNextHookEx(0, code, wparam, lparam) }
        };
    }

    let game_mode_result = RUNTIME.with(|state| {
        let mut binding = state.borrow_mut();
        let Some(runtime) = binding.as_mut() else {
            return None;
        };
        if !runtime.game_mode {
            return None;
        }

        let route = game_mode::route_locked_key(
            runtime,
            is_up,
            event_origin,
            virtual_key,
            event.flags,
            || unsafe { GetForegroundWindow() },
        );
        if route == game_mode::LockedKeyRoute::RequestUnlock {
            post_game_mode_change(runtime, false);
        }
        Some(route == game_mode::LockedKeyRoute::ConsumeRelease)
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

    let compatibility_unavailable = RUNTIME.with(|state| {
        state.borrow().as_ref().is_some_and(|runtime| {
            runtime_compatibility::should_bypass_unavailable_input(
                runtime.compatibility_input,
                runtime.engine.enabled(),
                super::input::compatibility::is_enabled(),
            )
        })
    });
    if compatibility_unavailable {
        let consumed = consume_bypassed_key(virtual_key, is_down);
        return if consumed {
            1
        } else {
            unsafe { CallNextHookEx(0, code, wparam, lparam) }
        };
    }

    if virtual_key as u16 == VK_SPACE {
        let ctrl_space_action = RUNTIME.with(|state| {
            let mut binding = state.borrow_mut();
            let Some(runtime) = binding.as_mut() else {
                return CtrlSpaceAction::PassThrough;
            };
            let action = handle_ctrl_space(runtime, event.flags, is_down);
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
            game_mode::release_key(runtime, virtual_key)
        });
        if swallowed {
            return 1;
        }
        return unsafe { CallNextHookEx(0, code, wparam, lparam) };
    }

    let consumed = RUNTIME.with(|state| {
        let mut binding = state.borrow_mut();
        binding.as_mut().is_some_and(|runtime| {
            ordinary_key::handle_keydown(
                runtime,
                virtual_key,
                ordinary_key::KeydownMetadata {
                    scan_code: event.scanCode,
                    flags: event.flags,
                    time: event.time,
                },
                event_origin,
            )
        })
    });
    if consumed {
        1
    } else {
        unsafe { CallNextHookEx(0, code, wparam, lparam) }
    }
}

fn update_modifier_event(
    shift_taps: &mut ShiftTapTracker,
    modifier_keys_down: &mut [bool; 256],
    modifier: u16,
    is_down: bool,
    event_time: u32,
    excluded: bool,
) -> bool {
    let shift_tap = shift_taps.update(modifier, is_down, event_time, modifier_keys_down);
    if excluded {
        shift_taps.invalidate_pending();
    }
    shift_tap && !excluded
}

fn update_hook_modifiers(
    runtime: &mut super::runtime::Runtime,
    modifier_event: Option<u16>,
    is_down: bool,
    event_time: u32,
    excluded: bool,
    snapshot: &[bool; 256],
) -> bool {
    reconcile_modifier_state(
        &mut runtime.shift_taps,
        &mut runtime.modifier_keys_down,
        snapshot,
        modifier_event,
    );
    let Some(modifier) = modifier_event else {
        return false;
    };

    let shift_tap = update_modifier_event(
        &mut runtime.shift_taps,
        &mut runtime.modifier_keys_down,
        modifier,
        is_down,
        event_time,
        excluded,
    );
    if modifier_breaks_game_mode_command(modifier) {
        runtime.game_mode_commands.reset();
    }
    if runtime.game_mode {
        runtime.shift_taps.invalidate_pending();
    }
    let compatibility_unavailable = runtime_compatibility::should_bypass_unavailable_input(
        runtime.compatibility_input,
        runtime.engine.enabled(),
        super::input::compatibility::is_enabled(),
    );
    shift_tap
        && mode_switch_allowed(runtime.engine.enabled(), runtime.game_mode)
        && runtime.mode_switch.shift_enabled()
        && !compatibility_unavailable
}

fn handle_ctrl_space(
    runtime: &mut super::runtime::Runtime,
    event_flags: u32,
    is_down: bool,
) -> CtrlSpaceAction {
    let modifiers = key_modifiers(VK_SPACE as u32, event_flags, &runtime.modifier_keys_down);
    let shortcut_enabled = mode_switch_allowed(runtime.engine.enabled(), runtime.game_mode)
        && runtime.mode_switch == super::runtime::ModeSwitchShortcut::CtrlSpace;
    runtime
        .ctrl_space_keys
        .update(is_down, shortcut_enabled, is_plain_ctrl_space(modifiers))
}

fn consume_bypassed_key(virtual_key: u32, is_down: bool) -> bool {
    RUNTIME.with(|state| {
        state.borrow_mut().as_mut().is_some_and(|runtime| {
            unavailable_key_event_consumed(
                &mut runtime.swallowed_keys,
                &mut runtime.command_key_repeat,
                &mut runtime.ctrl_space_keys,
                &mut runtime.game_mode_commands,
                virtual_key,
                is_down,
            )
        })
    })
}

fn unavailable_key_event_consumed(
    swallowed_keys: &mut [bool; 256],
    command_key_repeat: &mut super::runtime::CommandKeyRepeatState,
    ctrl_space_keys: &mut CtrlSpaceKeyTracker,
    game_mode_commands: &mut GameModeCommandRecognizer,
    virtual_key: u32,
    is_down: bool,
) -> bool {
    let vk = virtual_key as usize;
    if vk >= swallowed_keys.len() {
        return false;
    }
    if is_down {
        let ctrl_space_consumed = vk == VK_SPACE as usize
            && ctrl_space_keys.update(true, false, false) == CtrlSpaceAction::Consume;
        return ctrl_space_consumed
            || command_key_repeat.swallows_keydown(vk)
            || swallowed_keys[vk];
    }

    game_mode_commands.release_key(virtual_key as u16);
    let ctrl_space_consumed = vk == VK_SPACE as usize
        && ctrl_space_keys.update(false, false, false) == CtrlSpaceAction::Consume;
    let command_repeat_consumed = command_key_repeat.release(vk);
    let swallowed = swallowed_keys[vk];
    swallowed_keys[vk] = false;
    ctrl_space_consumed || command_repeat_consumed || swallowed
}

fn observe_typing_sound_event(
    queue: &mut KeySoundQueue,
    warning: &mut Option<String>,
    origin: KeyboardEventOrigin,
    virtual_key: usize,
    is_down: bool,
    enabled: bool,
    volume_percent: i32,
    window: windows_sys::Win32::Foundation::HWND,
    mut post_message: impl FnMut(windows_sys::Win32::Foundation::HWND, u32) -> Result<(), u32>,
) -> bool {
    if origin != KeyboardEventOrigin::Physical {
        return false;
    }
    if !queue.observe_key(virtual_key, is_down, enabled, volume_percent) {
        return false;
    }

    if let Err(error) = post_message(window, WM_TYPING_SOUND) {
        queue.notification_failed();
        *warning = Some(format!("打字音通知排入失敗（Windows 錯誤碼 {error}）。"));
        true
    } else {
        false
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
        request_candidate_refresh(runtime.main_window);
    }
}

fn remember_focus_passthrough(
    runtime: &mut super::runtime::Runtime,
    observation: FocusObservation,
    event_time: u32,
) {
    let changed = runtime
        .focus_passthrough
        .block_after_passthrough(observation, event_time);
    if changed
        && matches!(
            observation,
            FocusObservation::Unavailable { .. } | FocusObservation::Timeout { .. }
        )
    {
        runtime.status = "焦點探測逾時或不可用；字元已交由前景程式。".to_owned();
        request_candidate_refresh(runtime.main_window);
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
        request_candidate_refresh(runtime.main_window);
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

    request_candidate_refresh(runtime.main_window);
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
    request_candidate_refresh(runtime.main_window);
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
mod tests;
