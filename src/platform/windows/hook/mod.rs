mod candidate_refresh;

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

use liuflow::core::{
    engine::{Action, Engine, Key, Mode},
    width::{CharacterWidth, ShiftSpaceAction, full_width_fallback, shift_space_action},
};

use super::{
    input::ascii::printable_ascii,
    input::keyboard::{
        CtrlSpaceAction, CtrlSpaceKeyTracker, KeyModifiers, KeyboardEventOrigin, ShiftTapTracker,
        is_modifier_key, is_plain_ctrl_space, key_modifiers, keyboard_event_origin, map_key,
        modifier_breaks_game_mode_command, normalize_virtual_key, physical_modifier_snapshot,
        reconcile_modifier_state, should_consume_swallowed_repeat,
    },
    input::{
        exclusions::{ExclusionDecision, current_exclusion_decision},
        focus::{
            FocusObservation, FocusTarget, current_focus_observation, current_focus_target,
            focus_observation_matches,
        },
        game_mode::{GameModeCommandRecognizer, mode_switch_allowed},
    },
    runtime::{
        RUNTIME, WM_RUN_COMMAND, WM_SET_GAME_MODE, WM_TYPING_SOUND, command_message_id,
        compatibility as runtime_compatibility,
    },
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
                clear_full_width_key(&mut runtime.full_width_keys, vk);
            }
        });
    }
    let modifier_event = is_modifier_key(virtual_key).then_some(virtual_key as u16);
    let exclusion_state_changed = RUNTIME.with(|state| {
        if let Some(runtime) = state.borrow_mut().as_mut() {
            let changed = super::runtime::apply_exclusion_decision(runtime, exclusion_decision);
            let snapshot = physical_modifier_snapshot(modifier_event);
            reconcile_modifier_state(
                &mut runtime.shift_taps,
                &mut runtime.modifier_keys_down,
                &snapshot,
                modifier_event,
            );
            if let Some(modifier) = modifier_event {
                let shift_tap = update_modifier_event(
                    &mut runtime.shift_taps,
                    &mut runtime.modifier_keys_down,
                    modifier,
                    is_down,
                    event.time,
                    excluded,
                );
                if modifier_breaks_game_mode_command(modifier) {
                    runtime.game_mode_commands.reset();
                }
                if runtime.game_mode {
                    runtime.shift_taps.invalidate_pending();
                }
                let compatibility_unavailable =
                    runtime_compatibility::should_bypass_unavailable_input(
                        runtime.compatibility_input,
                        runtime.engine.enabled(),
                        super::input::compatibility::is_enabled(),
                    );
                if !excluded
                    && shift_tap
                    && mode_switch_allowed(runtime.engine.enabled(), runtime.game_mode)
                    && runtime.mode_switch.shift_enabled()
                    && !compatibility_unavailable
                {
                    toggle_mode_from_shift(runtime);
                }
                return changed;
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
        let consumed = RUNTIME.with(|state| {
            state.borrow_mut().as_mut().is_some_and(|runtime| {
                excluded_key_event_consumed(
                    &mut runtime.swallowed_keys,
                    &mut runtime.command_key_repeat,
                    &mut runtime.ctrl_space_keys,
                    &mut runtime.game_mode_commands,
                    vk,
                    virtual_key as u16,
                    is_down,
                )
            })
        });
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
        let consumed = RUNTIME.with(|state| {
            let mut state = state.borrow_mut();
            let Some(runtime) = state.as_mut() else {
                return false;
            };
            if is_down {
                let ctrl_space = vk == VK_SPACE as usize
                    && runtime.ctrl_space_keys.update(true, false, false)
                        == CtrlSpaceAction::Consume;
                return ctrl_space
                    || runtime.command_key_repeat.swallows_keydown(vk)
                    || runtime.swallowed_keys[vk];
            }

            runtime.game_mode_commands.release_key(virtual_key as u16);
            let ctrl_space = vk == VK_SPACE as usize
                && runtime.ctrl_space_keys.update(false, false, false) == CtrlSpaceAction::Consume;
            let command_repeat = runtime.command_key_repeat.release(vk);
            let swallowed = runtime.swallowed_keys[vk];
            runtime.swallowed_keys[vk] = false;
            ctrl_space || command_repeat || swallowed
        });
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
        let modifiers = key_modifiers(virtual_key, event.flags, &runtime.modifier_keys_down);
        let composing = runtime.engine.code().is_some();
        let shift_space = if virtual_key == VK_SPACE as u32
            && modifiers.shift
            && !modifiers.control
            && !modifiers.alt
            && !modifiers.windows
        {
            shift_space_decision(
                runtime.engine.enabled(),
                virtual_key,
                modifiers,
                runtime.allow_width_switch,
                runtime.engine.candidate_page_info().1,
            )
        } else {
            None
        };
        if shift_space == Some(ShiftSpaceAction::PassThrough) {
            runtime.game_mode_commands.reset();
            if was_swallowed {
                result = 1;
            }
            return;
        }

        let direct_ascii_candidate = runtime.character_width == CharacterWidth::Full
            && shift_space.is_none()
            && !modifiers.control
            && !modifiers.alt
            && !modifiers.windows;
        let ascii = direct_ascii_candidate
            .then(|| {
                printable_ascii(
                    virtual_key,
                    event.scanCode,
                    event.flags,
                    &runtime.modifier_keys_down,
                    unsafe { GetForegroundWindow() },
                )
            })
            .flatten();
        let potential_direct_input = ascii.is_some();
        let mut key = map_key(virtual_key, event.flags, &runtime.modifier_keys_down);
        if modifiers.shift
            && !modifiers.control
            && !modifiers.alt
            && !modifiers.windows
            && ascii.is_some()
            && matches!(key, Key::Shortcut)
        {
            key = Key::Other;
        }
        let toggle_width = shift_space == Some(ShiftSpaceAction::ToggleWidth);
        if !composing
            && should_consume_width_repeat(
                key,
                was_swallowed,
                composing,
                runtime.full_width_keys[vk],
                runtime.character_width,
            )
        {
            result = 1;
            return;
        }
        let requires_focus = matches!(key, Key::Character(_))
            || (composing && !matches!(key, Key::Shortcut))
            || potential_direct_input
            || toggle_width;
        let diagnostic_focus_started = if requires_focus && runtime.active_diagnostics().is_some() {
            Some(std::time::Instant::now())
        } else {
            None
        };
        let focus_observation = requires_focus.then(current_focus_observation);
        let diagnostic_focus_elapsed = diagnostic_focus_started.map(|started| started.elapsed());
        let diagnostic_focus_pids = match (
            runtime.active_diagnostics(),
            focus_observation,
            diagnostic_focus_elapsed,
        ) {
            (Some(session), Some(observation), Some(elapsed)) => {
                let process_ids = observation.diagnostic_process_ids();
                session.observe(
                    super::diagnostics::Event::Focus(
                        super::diagnostics::instrumentation::focus_state(
                            observation,
                            runtime.observed_compatibility_epoch.is_some(),
                        ),
                    ),
                    process_ids.0,
                    process_ids.1,
                    elapsed,
                );
                Some(process_ids)
            }
            _ => None,
        };

        let focus_guard_applies =
            matches!(key, Key::Character(_)) || potential_direct_input || toggle_width;
        let guard_passthrough = focus_guard_applies
            && runtime
                .focus_passthrough
                .must_pass_through(focus_observation.expect("focus-checked key needs focus state"));
        if guard_passthrough {
            observe_focus_state(
                runtime,
                super::diagnostics::FocusState::GuardHeld,
                diagnostic_focus_pids,
            );
            runtime.game_mode_commands.reset();
            return;
        }

        if requires_focus {
            let observation = focus_observation.expect("focus-checked key needs focus state");
            let decision = input_focus_decision(composing, runtime.target, observation);
            if diagnostic_focus_pids.is_some()
                && let Some(state) =
                    super::diagnostics::instrumentation::input_focus_state(decision)
            {
                observe_focus_state(runtime, state, diagnostic_focus_pids);
            }
            match decision {
                InputFocusDecision::Continue(target) if !composing => {
                    runtime.target = Some(target);
                }
                InputFocusDecision::Continue(_) => {}
                InputFocusDecision::PassThrough => {
                    remember_focus_passthrough(runtime, observation, event.time);
                    runtime.game_mode_commands.reset();
                    return;
                }
                InputFocusDecision::CancelComposition => {
                    runtime.engine.set_enabled(true);
                    runtime.target = None;
                    runtime.status = "組字已取消：前景視窗或焦點已變更。".to_owned();
                    runtime.game_mode_commands.reset();
                    if !was_swallowed {
                        remember_focus_passthrough(runtime, observation, event.time);
                    }
                    request_candidate_refresh(runtime.main_window);
                    result = if was_swallowed { 1 } else { 0 };
                    return;
                }
            }
        }

        if !composing
            && !matches!(key, Key::Character(_))
            && !potential_direct_input
            && !toggle_width
        {
            runtime.game_mode_commands.reset();
            return;
        }

        if should_consume_width_repeat(
            key,
            was_swallowed,
            composing,
            runtime.full_width_keys[vk],
            runtime.character_width,
        ) {
            result = 1;
            return;
        }

        if toggle_width {
            super::runtime::toggle_character_width_state(runtime);
            runtime.swallowed_keys[vk] = true;
            runtime.command_key_repeat.begin(vk);
            runtime.game_mode_commands.reset();
            result = 1;
            request_candidate_refresh(runtime.main_window);
            return;
        }

        let (action, emitted_full_width) =
            process_with_width_fallback(&mut runtime.engine, key, runtime.character_width, ascii);
        record_full_width_key_result(&mut runtime.full_width_keys, vk, emitted_full_width);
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
                let is_selected_command =
                    super::runtime::selected_text::conversion_kind(command).is_some();
                let message_parameter = if is_selected_command {
                    if !runtime_compatibility::selection_conversion_allowed(
                        super::input::compatibility::is_enabled(),
                        command_focus,
                    ) {
                        runtime.selected_text.cancel();
                        runtime.status = "相容輸入模式不支援選取轉換；未送出文字。".to_owned();
                        None
                    } else {
                        match runtime.selected_text.begin(
                            command,
                            event.time,
                            command_focus,
                            runtime.engine.dictionary_snapshot(),
                            runtime.engine.output_script(),
                        ) {
                            Ok(id) => super::runtime::selected_text::encode_operation_id(id),
                            Err(error) => {
                                runtime.status = error.message().to_owned();
                                None
                            }
                        }
                    }
                } else {
                    runtime.selected_text.cancel();
                    Some(0)
                };
                if let Some(message_parameter) = message_parameter {
                    let posted = unsafe {
                        PostMessageW(
                            runtime.main_window,
                            WM_RUN_COMMAND,
                            command_message_id(command),
                            message_parameter,
                        )
                    };
                    if posted == 0 {
                        let error = unsafe { GetLastError() };
                        if is_selected_command {
                            if let Some(id) = super::runtime::selected_text::decode_operation_id(
                                message_parameter,
                            ) {
                                runtime.selected_text.cancel_matching(id);
                            }
                        }
                        runtime.status = format!(
                            "快速命令無法排入執行（Windows 錯誤碼 {error}）；命令文字未送出。"
                        );
                    } else if is_selected_command {
                        runtime.status = "選取轉換已排程；正在檢查原欄位。".to_owned();
                    }
                }
                result = 1;
            }
        }
        request_candidate_refresh(runtime.main_window);
    });

    if result == 0 {
        unsafe { CallNextHookEx(0, code, wparam, lparam) }
    } else {
        result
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

fn excluded_key_event_consumed(
    swallowed_keys: &mut [bool; 256],
    command_key_repeat: &mut super::runtime::CommandKeyRepeatState,
    ctrl_space_keys: &mut CtrlSpaceKeyTracker,
    game_mode_commands: &mut GameModeCommandRecognizer,
    vk: usize,
    virtual_key: u16,
    is_down: bool,
) -> bool {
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

    game_mode_commands.release_key(virtual_key);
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

fn shift_space_decision(
    enabled: bool,
    virtual_key: u32,
    modifiers: KeyModifiers,
    allow_width_switch: bool,
    page_count: usize,
) -> Option<ShiftSpaceAction> {
    if !enabled
        || virtual_key != VK_SPACE as u32
        || !modifiers.shift
        || modifiers.control
        || modifiers.alt
        || modifiers.windows
    {
        return None;
    }
    Some(shift_space_action(allow_width_switch, page_count))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum InputFocusDecision {
    Continue(FocusTarget),
    PassThrough,
    CancelComposition,
}

fn input_focus_decision(
    composing: bool,
    expected_target: Option<FocusTarget>,
    observation: FocusObservation,
) -> InputFocusDecision {
    if composing {
        if focus_observation_matches(observation, expected_target) {
            expected_target
                .map(InputFocusDecision::Continue)
                .unwrap_or(InputFocusDecision::CancelComposition)
        } else {
            InputFocusDecision::CancelComposition
        }
    } else {
        observation
            .editable_target()
            .map(InputFocusDecision::Continue)
            .unwrap_or(InputFocusDecision::PassThrough)
    }
}

fn observe_focus_state(
    runtime: &super::runtime::Runtime,
    state: super::diagnostics::FocusState,
    process_ids: Option<(Option<u32>, Option<u32>)>,
) {
    let (Some(session), Some((foreground_pid, focus_pid))) =
        (runtime.active_diagnostics(), process_ids)
    else {
        return;
    };
    session.observe(
        super::diagnostics::Event::Focus(state),
        foreground_pid,
        focus_pid,
        std::time::Duration::ZERO,
    );
}

fn should_consume_width_repeat(
    key: Key,
    was_swallowed: bool,
    composing: bool,
    was_direct_wide: bool,
    width: CharacterWidth,
) -> bool {
    if !was_swallowed {
        return false;
    }
    if was_direct_wide {
        return width == CharacterWidth::Half;
    }
    should_consume_swallowed_repeat(key, was_swallowed, composing)
}

fn record_full_width_key_result(
    full_width_keys: &mut [bool; 256],
    virtual_key: usize,
    emitted_full_width: bool,
) {
    if let Some(marked) = full_width_keys.get_mut(virtual_key) {
        *marked = emitted_full_width;
    }
}

fn clear_full_width_key(full_width_keys: &mut [bool; 256], virtual_key: usize) {
    if let Some(marked) = full_width_keys.get_mut(virtual_key) {
        *marked = false;
    }
}

fn process_with_width_fallback(
    engine: &mut Engine,
    key: Key,
    width: CharacterWidth,
    ascii: Option<char>,
) -> (Action, bool) {
    let action = engine.process(key);
    let Some(text) = full_width_fallback(width, &action, engine.code().is_some(), ascii) else {
        return (action, false);
    };
    (Action::Commit(text), true)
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
