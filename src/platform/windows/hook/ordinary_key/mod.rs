use windows_sys::Win32::{
    Foundation::GetLastError,
    UI::{
        Input::KeyboardAndMouse::VK_SPACE,
        WindowsAndMessaging::{GetForegroundWindow, PostMessageW},
    },
};

use liuflow::core::{
    engine::{Action, Command, Key},
    width::{CharacterWidth, ShiftSpaceAction, full_width_fallback, shift_space_action},
};

use super::super::{
    diagnostics,
    input::{
        ascii::printable_ascii,
        focus::{
            FocusObservation, FocusTarget, current_focus_observation, current_focus_target,
            focus_observation_matches,
        },
        keyboard::{
            KeyModifiers, KeyboardEventOrigin, key_modifiers, map_key,
            should_consume_swallowed_repeat,
        },
    },
    runtime::{
        self, Runtime, WM_RUN_COMMAND, command_message_id, compatibility as runtime_compatibility,
    },
};

use super::{
    InputFocusDecision, game_mode, post_game_mode_change, remember_focus_passthrough,
    request_candidate_refresh,
};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy)]
pub(super) struct KeydownMetadata {
    pub(super) scan_code: u32,
    pub(super) flags: u32,
    pub(super) time: u32,
}

#[derive(Clone, Copy)]
struct EngineActionContext {
    virtual_key: u32,
    key: Key,
    event_origin: KeyboardEventOrigin,
    event_time: u32,
    focus_observation: Option<FocusObservation>,
    was_swallowed: bool,
}

pub(super) fn handle_keydown(
    runtime: &mut Runtime,
    virtual_key: u32,
    event: KeydownMetadata,
    event_origin: KeyboardEventOrigin,
) -> bool {
    handle_keydown_with_focus(
        runtime,
        virtual_key,
        event,
        event_origin,
        current_focus_observation,
        current_focus_target,
    )
}

fn handle_keydown_with_focus(
    runtime: &mut Runtime,
    virtual_key: u32,
    event: KeydownMetadata,
    event_origin: KeyboardEventOrigin,
    observe_focus: impl FnOnce() -> FocusObservation,
    current_target: impl FnOnce() -> Option<FocusTarget>,
) -> bool {
    let vk = virtual_key as usize;
    if runtime.command_key_repeat.swallows_keydown(vk) {
        return true;
    }
    if !runtime.engine.enabled() {
        runtime.game_mode_commands.reset();
        return false;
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
        return was_swallowed;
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
                event.scan_code,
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
        return true;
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
    let focus_observation = requires_focus.then(observe_focus);
    let diagnostic_focus_elapsed = diagnostic_focus_started.map(|started| started.elapsed());
    let diagnostic_focus_pids = match (
        runtime.active_diagnostics(),
        focus_observation,
        diagnostic_focus_elapsed,
    ) {
        (Some(session), Some(observation), Some(elapsed)) => {
            let process_ids = observation.diagnostic_process_ids();
            session.observe(
                diagnostics::Event::Focus(diagnostics::instrumentation::focus_state(
                    observation,
                    runtime.observed_compatibility_epoch.is_some(),
                )),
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
            diagnostics::FocusState::GuardHeld,
            diagnostic_focus_pids,
        );
        runtime.game_mode_commands.reset();
        return false;
    }

    if requires_focus {
        let observation = focus_observation.expect("focus-checked key needs focus state");
        let decision = input_focus_decision(composing, runtime.target, observation);
        if diagnostic_focus_pids.is_some()
            && let Some(state) = diagnostics::instrumentation::input_focus_state(decision)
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
                return false;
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
                return was_swallowed;
            }
        }
    }

    if !composing && !matches!(key, Key::Character(_)) && !potential_direct_input && !toggle_width {
        runtime.game_mode_commands.reset();
        return false;
    }

    if should_consume_width_repeat(
        key,
        was_swallowed,
        composing,
        runtime.full_width_keys[vk],
        runtime.character_width,
    ) {
        return true;
    }

    if toggle_width {
        runtime::toggle_character_width_state(runtime);
        runtime.swallowed_keys[vk] = true;
        runtime.command_key_repeat.begin(vk);
        runtime.game_mode_commands.reset();
        request_candidate_refresh(runtime.main_window);
        return true;
    }

    let (action, emitted_full_width) =
        process_with_width_fallback(&mut runtime.engine, key, runtime.character_width, ascii);
    record_full_width_key_result(&mut runtime.full_width_keys, vk, emitted_full_width);
    let consumed = apply_engine_action(
        runtime,
        EngineActionContext {
            virtual_key,
            key,
            event_origin,
            event_time: event.time,
            focus_observation,
            was_swallowed,
        },
        action,
        current_target,
    );
    request_candidate_refresh(runtime.main_window);
    consumed
}

fn apply_engine_action(
    runtime: &mut Runtime,
    context: EngineActionContext,
    action: Action,
    current_target: impl FnOnce() -> Option<FocusTarget>,
) -> bool {
    let vk = context.virtual_key as usize;

    match action {
        Action::PassThrough => {
            runtime.game_mode_commands.reset();
            context.was_swallowed
        }
        Action::Updated => {
            runtime.swallowed_keys[vk] = true;
            if game_mode::observe_lock_suffix_keydown(
                runtime,
                context.event_origin,
                context.virtual_key,
                context.key,
                context
                    .focus_observation
                    .and_then(FocusObservation::editable_target),
                || unsafe { GetForegroundWindow() },
            ) {
                post_game_mode_change(runtime, true);
            }
            true
        }
        Action::Cancelled => {
            runtime.game_mode_commands.reset();
            runtime.swallowed_keys[vk] = true;
            runtime.target = None;
            true
        }
        Action::CancelledPassThrough => {
            runtime.game_mode_commands.reset();
            runtime.target = None;
            context.was_swallowed
        }
        Action::Commit(text) => {
            runtime.game_mode_commands.reset();
            runtime.swallowed_keys[vk] = true;
            let target = runtime.target.take();
            match target {
                Some(target) if current_target() == Some(target) => {
                    runtime::enqueue_commit(runtime, target, text, "送字已排程。");
                }
                _ => {
                    runtime.status = "送字前焦點已變更，已取消且未重送。".to_owned();
                }
            }
            true
        }
        Action::Command(command) => {
            runtime.game_mode_commands.reset();
            runtime.swallowed_keys[vk] = true;
            runtime.command_key_repeat.begin(vk);
            dispatch_command(runtime, context, command);
            true
        }
    }
}

fn dispatch_command(runtime: &mut Runtime, context: EngineActionContext, command: Command) {
    let command_focus = runtime.target;
    runtime.target = None;
    game_mode::begin_lock_after_command(
        runtime,
        command,
        context.event_origin,
        command_focus,
        context.key,
        context.virtual_key,
        || unsafe { GetForegroundWindow() },
    );
    let is_selected_command = runtime::selected_text::conversion_kind(command).is_some();
    let message_parameter = if is_selected_command {
        if !runtime_compatibility::selection_conversion_allowed(
            super::super::input::compatibility::is_enabled(),
            command_focus,
        ) {
            runtime.selected_text.cancel();
            runtime.status = "相容輸入模式不支援選取轉換；未送出文字。".to_owned();
            None
        } else {
            match runtime.selected_text.begin(
                command,
                context.event_time,
                command_focus,
                runtime.engine.dictionary_snapshot(),
                runtime.engine.output_script(),
            ) {
                Ok(id) => runtime::selected_text::encode_operation_id(id),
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
                if let Some(id) = runtime::selected_text::decode_operation_id(message_parameter) {
                    runtime.selected_text.cancel_matching(id);
                }
            }
            runtime.status =
                format!("快速命令無法排入執行（Windows 錯誤碼 {error}）；命令文字未送出。");
        } else if is_selected_command {
            runtime.status = "選取轉換已排程；正在檢查原欄位。".to_owned();
        }
    }
}

pub(super) fn input_focus_decision(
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
    runtime: &Runtime,
    state: diagnostics::FocusState,
    process_ids: Option<(Option<u32>, Option<u32>)>,
) {
    let (Some(session), Some((foreground_pid, focus_pid))) =
        (runtime.active_diagnostics(), process_ids)
    else {
        return;
    };
    session.observe(
        diagnostics::Event::Focus(state),
        foreground_pid,
        focus_pid,
        std::time::Duration::ZERO,
    );
}

pub(super) fn shift_space_decision(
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

pub(super) fn should_consume_width_repeat(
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

pub(super) fn record_full_width_key_result(
    full_width_keys: &mut [bool; 256],
    virtual_key: usize,
    emitted_full_width: bool,
) {
    if let Some(marked) = full_width_keys.get_mut(virtual_key) {
        *marked = emitted_full_width;
    }
}

pub(super) fn clear_full_width_key(full_width_keys: &mut [bool; 256], virtual_key: usize) {
    if let Some(marked) = full_width_keys.get_mut(virtual_key) {
        *marked = false;
    }
}

pub(super) fn process_with_width_fallback(
    engine: &mut liuflow::core::engine::Engine,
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

#[cfg(test)]
mod action_tests_placeholder {
    // RED-to-GREEN test module is added alongside the extracted handler.
}
