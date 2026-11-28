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

#[derive(Debug)]
pub(super) enum SendError {
    StaleTarget,
    Excluded(ExclusionReason),
    ExclusionUnavailable,
    Partial(u32, u32),
}

pub(super) fn send_text(
    expected_target: FocusTarget,
    text: &str,
    rules: &ExclusionRules,
) -> Result<(), SendError> {
    send_text_with(
        expected_target,
        text,
        rules,
        current_exclusion_decision,
        current_focus_target,
        |inputs| unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                size_of::<INPUT>() as i32,
            )
        },
    )
}

fn send_text_with(
    expected_target: FocusTarget,
    text: &str,
    rules: &ExclusionRules,
    current_policy: impl FnOnce(&ExclusionRules) -> ExclusionDecision,
    current_focus: impl FnOnce() -> Option<FocusTarget>,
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

    let utf16: Vec<u16> = text.encode_utf16().collect();
    let mut inputs = Vec::with_capacity(utf16.len().saturating_mul(2));
    for unit in utf16 {
        inputs.push(input_event(unit, 0));
        inputs.push(input_event(unit, KEYEVENTF_KEYUP));
    }

    let expected = inputs.len() as u32;
    let inserted = inject(&inputs);
    if inserted == expected {
        Ok(())
    } else {
        // The OS may have accepted only part of the text. Never retry this input.
        Err(SendError::Partial(inserted, expected))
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
