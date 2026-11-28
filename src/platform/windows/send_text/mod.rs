use std::mem::{size_of, zeroed};

use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, SendInput,
};

use liuflow::core::exclusions::{ExclusionReason, ExclusionRules};

use super::input::{
    exclusions::{ExclusionDecision, current_exclusion_decision},
    focus::{FocusTarget, current_focus_target},
};

pub(super) const INJECTION_TAG: usize = 0x4C49_5546_4C4F_5701;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum PreparationError {
    TooLarge,
    AllocationFailed,
}

pub(super) struct PreparedText {
    inputs: Vec<INPUT>,
    event_count: u32,
}

#[derive(Debug)]
pub(super) enum SendError {
    Preparation(PreparationError),
    Cancelled,
    StaleTarget,
    Excluded(ExclusionReason),
    ExclusionUnavailable,
    Partial(u32, u32),
}

fn checked_event_count(utf16_len: usize) -> Result<u32, PreparationError> {
    utf16_len
        .checked_mul(2)
        .and_then(|count| u32::try_from(count).ok())
        .ok_or(PreparationError::TooLarge)
}

pub(super) fn prepare_text(text: &str) -> Result<PreparedText, PreparationError> {
    let event_count = checked_event_count(text.encode_utf16().count())?;
    let capacity = usize::try_from(event_count).map_err(|_| PreparationError::TooLarge)?;
    let mut inputs = Vec::new();
    inputs
        .try_reserve_exact(capacity)
        .map_err(|_| PreparationError::AllocationFailed)?;

    for unit in text.encode_utf16() {
        inputs.push(input_event(unit, 0));
        inputs.push(input_event(unit, KEYEVENTF_KEYUP));
    }

    Ok(PreparedText {
        inputs,
        event_count,
    })
}

pub(super) fn send_text(
    expected_target: FocusTarget,
    text: &str,
    rules: &ExclusionRules,
) -> Result<(), SendError> {
    let prepared = prepare_text(text).map_err(SendError::Preparation)?;
    send_prepared_text(expected_target, &prepared, rules, || true)
}

pub(super) fn send_prepared_text(
    expected_target: FocusTarget,
    prepared: &PreparedText,
    rules: &ExclusionRules,
    still_current: impl FnOnce() -> bool,
) -> Result<(), SendError> {
    send_prepared_with(
        expected_target,
        prepared,
        rules,
        current_exclusion_decision,
        current_focus_target,
        still_current,
        crate::platform::windows::input::compatibility::capture_epoch,
        |_| unsafe {
            SendInput(
                prepared.event_count,
                prepared.inputs.as_ptr(),
                size_of::<INPUT>() as i32,
            )
        },
    )
}

fn send_prepared_with(
    expected_target: FocusTarget,
    prepared: &PreparedText,
    rules: &ExclusionRules,
    current_policy: impl FnOnce(&ExclusionRules) -> ExclusionDecision,
    current_focus: impl FnOnce() -> Option<FocusTarget>,
    still_current: impl FnOnce() -> bool,
    current_compatibility_epoch: impl FnOnce() -> Option<u64>,
    inject: impl FnOnce(&[INPUT]) -> u32,
) -> Result<(), SendError> {
    match current_policy(rules) {
        ExclusionDecision::Allowed => {}
        ExclusionDecision::Excluded(reason) => return Err(SendError::Excluded(reason)),
        ExclusionDecision::Unavailable => return Err(SendError::ExclusionUnavailable),
    }

    if current_focus() != Some(expected_target) {
        return Err(SendError::StaleTarget);
    }

    let stale_compatibility_target = expected_target
        .compatibility_epoch()
        .is_some_and(|epoch| current_compatibility_epoch() != Some(epoch));
    if stale_compatibility_target || !still_current() {
        return Err(SendError::Cancelled);
    }

    let inserted = inject(&prepared.inputs);
    if inserted == prepared.event_count {
        Ok(())
    } else {
        // The OS may have accepted only part of the text. Never retry this input.
        Err(SendError::Partial(inserted, prepared.event_count))
    }
}

fn input_event(unit: u16, flags: u32) -> INPUT {
    let mut input: INPUT = unsafe { zeroed() };
    input.r#type = INPUT_KEYBOARD;
    input.Anonymous = INPUT_0 {
        ki: KEYBDINPUT {
            wVk: 0,
            wScan: unit,
            dwFlags: KEYEVENTF_UNICODE | flags,
            time: 0,
            dwExtraInfo: INJECTION_TAG,
        },
    };
    input
}

#[cfg(test)]
mod tests;
