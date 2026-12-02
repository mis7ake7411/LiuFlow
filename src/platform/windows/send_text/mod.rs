use std::{
    mem::{size_of, zeroed},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, SendInput,
};

use liuflow::core::exclusions::{ExclusionReason, ExclusionRules};

use super::input::{
    exclusions::{ExclusionDecision, current_exclusion_decision},
    focus::{FocusTarget, current_focus_target},
};

pub(super) const INJECTION_TAG: usize = 0x4C49_5546_4C4F_5701;

pub(super) mod worker;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum PreparationError {
    TooLarge,
    AllocationFailed,
}

pub(super) struct PreparedText {
    inputs: Vec<INPUT>,
    event_count: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct SendTimings {
    pub(super) preparation: Option<Duration>,
    pub(super) guard: Option<Duration>,
    pub(super) send_input: Option<Duration>,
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

pub(super) fn send_text_cancellable(
    expected_target: FocusTarget,
    text: &str,
    rules: &ExclusionRules,
    cancelled: &AtomicBool,
    shutting_down: &AtomicBool,
    timings: Option<&mut SendTimings>,
) -> Result<(), SendError> {
    if cancelled.load(Ordering::Acquire) || shutting_down.load(Ordering::Acquire) {
        return Err(SendError::Cancelled);
    }
    send_text_with_guard(
        expected_target,
        text,
        rules,
        || !cancelled.load(Ordering::Acquire) && !shutting_down.load(Ordering::Acquire),
        timings,
    )
}

fn send_text_with_guard(
    expected_target: FocusTarget,
    text: &str,
    rules: &ExclusionRules,
    still_current: impl FnOnce() -> bool,
    mut timings: Option<&mut SendTimings>,
) -> Result<(), SendError> {
    let preparation_started = timings.as_ref().map(|_| Instant::now());
    let prepared = prepare_text(text);
    if let (Some(started), Some(timings)) = (preparation_started, timings.as_deref_mut()) {
        timings.preparation = Some(started.elapsed());
    }
    let prepared = prepared.map_err(SendError::Preparation)?;
    send_prepared_with_system(expected_target, &prepared, rules, still_current, timings)
}

pub(super) fn send_prepared_text(
    expected_target: FocusTarget,
    prepared: &PreparedText,
    rules: &ExclusionRules,
    still_current: impl FnOnce() -> bool,
) -> Result<(), SendError> {
    send_prepared_with_system(expected_target, prepared, rules, still_current, None)
}

fn send_prepared_with_system(
    expected_target: FocusTarget,
    prepared: &PreparedText,
    rules: &ExclusionRules,
    still_current: impl FnOnce() -> bool,
    timings: Option<&mut SendTimings>,
) -> Result<(), SendError> {
    send_prepared_with_timing(
        expected_target,
        prepared,
        rules,
        current_exclusion_decision,
        current_focus_target,
        still_current,
        crate::platform::windows::input::compatibility::capture_epoch,
        timings,
        |inputs| unsafe {
            SendInput(
                prepared.event_count,
                inputs.as_ptr(),
                size_of::<INPUT>() as i32,
            )
        },
    )
}

fn send_prepared_with_timing(
    expected_target: FocusTarget,
    prepared: &PreparedText,
    rules: &ExclusionRules,
    current_policy: impl FnOnce(&ExclusionRules) -> ExclusionDecision,
    current_focus: impl FnOnce() -> Option<FocusTarget>,
    still_current: impl FnOnce() -> bool,
    current_compatibility_epoch: impl FnOnce() -> Option<u64>,
    mut timings: Option<&mut SendTimings>,
    inject: impl FnOnce(&[INPUT]) -> u32,
) -> Result<(), SendError> {
    let guard_started = timings.as_ref().map(|_| Instant::now());
    let guard_result: Result<(), SendError> = (|| {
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
        Ok(())
    })();
    if let (Some(started), Some(timings)) = (guard_started, timings.as_deref_mut()) {
        timings.guard = Some(started.elapsed());
    }
    guard_result?;

    let send_input_started = timings.as_ref().map(|_| Instant::now());
    let inserted = inject(&prepared.inputs);
    if let (Some(started), Some(timings)) = (send_input_started, timings.as_deref_mut()) {
        timings.send_input = Some(started.elapsed());
    }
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
