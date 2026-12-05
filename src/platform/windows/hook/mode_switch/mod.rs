use liuflow::core::engine::{Engine, Mode};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_SPACE;

use super::super::{
    input::{
        compatibility,
        focus::{FocusTarget, current_focus_target},
        game_mode::mode_switch_allowed,
        keyboard::{
            CtrlSpaceAction, ShiftTapTracker, is_plain_ctrl_space, key_modifiers,
            modifier_breaks_game_mode_command, reconcile_modifier_state,
        },
    },
    runtime::{self, compatibility as runtime_compatibility},
};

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

pub(super) fn update_hook_modifiers(
    runtime: &mut runtime::Runtime,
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
        compatibility::is_enabled(),
    );
    shift_tap
        && mode_switch_allowed(runtime.engine.enabled(), runtime.game_mode)
        && runtime.mode_switch.shift_enabled()
        && !compatibility_unavailable
}

pub(super) fn handle_ctrl_space(
    runtime: &mut runtime::Runtime,
    event_flags: u32,
    is_down: bool,
) -> CtrlSpaceAction {
    let modifiers = key_modifiers(VK_SPACE as u32, event_flags, &runtime.modifier_keys_down);
    let shortcut_enabled = mode_switch_allowed(runtime.engine.enabled(), runtime.game_mode)
        && runtime.mode_switch == runtime::ModeSwitchShortcut::CtrlSpace;
    runtime
        .ctrl_space_keys
        .update(is_down, shortcut_enabled, is_plain_ctrl_space(modifiers))
}

pub(super) fn toggle_mode_from_shift(
    runtime: &mut runtime::Runtime,
    mut focus_target: impl FnMut() -> Option<FocusTarget>,
) {
    runtime.game_mode_commands.reset();
    let composing = runtime.engine.code().is_some();
    let current_target = focus_target();
    if shift_toggle_decision(composing, runtime.target, current_target)
        == ShiftToggleDecision::CancelComposition
    {
        runtime.engine.set_enabled(true);
        runtime.target = None;
        runtime.status = "組字已取消：前景視窗或焦點已變更，未切換模式。".to_owned();
        super::request_candidate_refresh(runtime.main_window);
        return;
    }

    let original_target = runtime.target;
    let raw_code = runtime.engine.toggle_mode();
    runtime.target = None;
    runtime.focus_passthrough.reset();

    if let Some(raw_code) = raw_code {
        let target = original_target.filter(|target| focus_target() == Some(*target));
        if let Some(target) = target {
            runtime::enqueue_commit(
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
            Mode::Chinese => "已切換至中文模式。".to_owned(),
            Mode::English => "已切換至英文模式。".to_owned(),
        };
    }

    super::request_candidate_refresh(runtime.main_window);
}

pub(super) fn toggle_mode_from_ctrl_space(runtime: &mut runtime::Runtime) {
    runtime.game_mode_commands.reset();
    let current_target = current_focus_target();
    let outcome = apply_ctrl_space_mode_switch(&mut runtime.engine, runtime.target, current_target);
    runtime.target = None;
    runtime::clear_pending_commits(runtime);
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
    super::request_candidate_refresh(runtime.main_window);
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
