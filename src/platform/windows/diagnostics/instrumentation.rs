use crate::platform::windows::{
    diagnostics::{FocusState, ForegroundState, SendState},
    hook::InputFocusDecision,
    input::{exclusions::ExclusionDecision, focus::FocusObservation},
    send_text::{PreparationError, SendError},
};

pub(in crate::platform::windows) fn focus_state(observation: FocusObservation) -> FocusState {
    match observation {
        FocusObservation::Editable(target) if target.compatibility_epoch().is_some() => {
            FocusState::CompatibilityEditable
        }
        FocusObservation::Editable(_) => FocusState::StrictEditable,
        FocusObservation::Ineligible(target) if target.compatibility_epoch().is_some() => {
            FocusState::CompatibilityIneligible
        }
        FocusObservation::Ineligible(_) => FocusState::StrictIneligible,
        FocusObservation::Unavailable { .. } => FocusState::StrictUnavailable,
        FocusObservation::Timeout { .. } => FocusState::StrictTimeout,
        FocusObservation::NoTarget { .. } => FocusState::StrictNoTarget,
    }
}

pub(in crate::platform::windows) fn input_focus_state(
    decision: InputFocusDecision,
) -> Option<FocusState> {
    match decision {
        InputFocusDecision::Continue(_) => None,
        InputFocusDecision::PassThrough => Some(FocusState::FreshPassThrough),
        InputFocusDecision::CancelComposition => Some(FocusState::Blocked),
    }
}

pub(in crate::platform::windows) fn foreground_state(
    decision: ExclusionDecision,
) -> ForegroundState {
    match decision {
        ExclusionDecision::Allowed => ForegroundState::Eligible,
        ExclusionDecision::Excluded(_) => ForegroundState::Excluded,
        ExclusionDecision::Unavailable => ForegroundState::Unavailable,
    }
}

pub(in crate::platform::windows) fn send_state(result: &Result<(), SendError>) -> SendState {
    match result {
        Ok(()) => SendState::Sent,
        Err(SendError::Preparation(PreparationError::TooLarge)) => SendState::TooLarge,
        Err(SendError::Preparation(PreparationError::AllocationFailed)) => {
            SendState::AllocationFailed
        }
        Err(SendError::Cancelled) => SendState::Cancelled,
        Err(SendError::StaleTarget) => SendState::Stale,
        Err(SendError::Excluded(_)) => SendState::Excluded,
        Err(SendError::ExclusionUnavailable) => SendState::ExclusionUnavailable,
        Err(SendError::Partial(0, _)) => SendState::NoEventsAccepted,
        Err(SendError::Partial(_, _)) => SendState::Partial,
    }
}

pub(in crate::platform::windows) fn candidate_shown_transition(
    was_visible: bool,
    is_visible: bool,
) -> bool {
    !was_visible && is_visible
}
