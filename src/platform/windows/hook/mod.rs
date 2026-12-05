mod candidate_refresh;
mod game_mode;
mod mode_switch;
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

use super::{
    input::keyboard::{
        CtrlSpaceAction, CtrlSpaceKeyTracker, KeyboardEventOrigin, is_modifier_key, key_modifiers,
        keyboard_event_origin, normalize_virtual_key, physical_modifier_snapshot,
    },
    input::{
        exclusions::{ExclusionDecision, current_exclusion_decision},
        focus::{FocusObservation, FocusTarget, current_focus_target},
        game_mode::GameModeCommandRecognizer,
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
            if mode_switch::update_hook_modifiers(
                runtime,
                modifier_event,
                is_down,
                event.time,
                excluded,
                &snapshot,
            ) {
                mode_switch::toggle_mode_from_shift(runtime, current_focus_target);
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
            let action = mode_switch::handle_ctrl_space(runtime, event.flags, is_down);
            if action == CtrlSpaceAction::ToggleMode {
                mode_switch::toggle_mode_from_ctrl_space(runtime);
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

#[cfg(test)]
mod tests;
