#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::platform::windows) enum Event {
    Mode(ModeState),
    Foreground(ForegroundState),
    Focus(FocusState),
    Send(SendState),
    SendQueueWait,
    SendPreparation,
    SendGuard,
    SendInput,
    SendBatchCandidateRefreshReturn,
    CandidateRefreshReturn,
    CandidateShown,
    CandidateRefreshTextComposition,
    CandidateRefreshLabelText,
    CandidateRefreshCursorWorkAreaMeasure,
    CandidateRefreshChildLayout,
    CandidateRefreshChildSetWindowPos,
    CandidateRefreshPopupPresent,
    CandidateRefreshPopupSetWindowPos,
    CandidateRefreshShownDiagnosticPids,
}

impl Event {
    pub(super) fn category(self) -> &'static str {
        match self {
            Self::Mode(ModeState::Chinese) => "mode_chinese",
            Self::Mode(ModeState::English) => "mode_english",
            Self::Mode(ModeState::CompatibilityOn) => "mode_compatibility_on",
            Self::Mode(ModeState::CompatibilityOff) => "mode_compatibility_off",
            Self::Mode(ModeState::CompatibilityUnavailable) => "mode_compatibility_unavailable",
            Self::Mode(ModeState::Enabled) => "mode_enabled",
            Self::Mode(ModeState::Disabled) => "mode_disabled",
            Self::Mode(ModeState::Locked) => "mode_locked",
            Self::Mode(ModeState::Unlocked) => "mode_unlocked",
            Self::Foreground(ForegroundState::Eligible) => "foreground_eligible",
            Self::Foreground(ForegroundState::Excluded) => "foreground_excluded",
            Self::Foreground(ForegroundState::Unavailable) => "foreground_unavailable",
            Self::Focus(FocusState::StrictEditable) => "focus_strict_editable",
            Self::Focus(FocusState::StrictIneligible) => "focus_strict_ineligible",
            Self::Focus(FocusState::StrictUnavailable) => "focus_strict_unavailable",
            Self::Focus(FocusState::StrictTimeout) => "focus_strict_timeout",
            Self::Focus(FocusState::StrictNoTarget) => "focus_strict_no_target",
            Self::Focus(FocusState::CompatibilityEditable) => "focus_compatibility_editable",
            Self::Focus(FocusState::CompatibilityIneligible) => "focus_compatibility_ineligible",
            Self::Focus(FocusState::CompatibilityUnavailable) => "focus_compatibility_unavailable",
            Self::Focus(FocusState::CompatibilityTimeout) => "focus_compatibility_timeout",
            Self::Focus(FocusState::CompatibilityNoTarget) => "focus_compatibility_no_target",
            Self::Focus(FocusState::GuardHeld) => "focus_guard_held",
            Self::Focus(FocusState::FreshPassThrough) => "focus_fresh_passthrough",
            Self::Focus(FocusState::Recovered) => "focus_recovered",
            Self::Focus(FocusState::Blocked) => "focus_blocked",
            Self::Focus(FocusState::Excluded) => "focus_excluded",
            Self::Focus(FocusState::Unknown) => "focus_unknown",
            Self::Send(SendState::Sent) => "send_sent",
            Self::Send(SendState::TooLarge) => "send_too_large",
            Self::Send(SendState::AllocationFailed) => "send_allocation_failed",
            Self::Send(SendState::Cancelled) => "send_cancelled",
            Self::Send(SendState::Stale) => "send_stale",
            Self::Send(SendState::Partial) => "send_partial",
            Self::Send(SendState::NoEventsAccepted) => "send_no_events_accepted",
            Self::Send(SendState::Excluded) => "send_excluded",
            Self::Send(SendState::ExclusionUnavailable) => "send_exclusion_unavailable",
            Self::SendQueueWait => "send_queue_wait",
            Self::SendPreparation => "send_prepare",
            Self::SendGuard => "send_guard",
            Self::SendInput => "send_input",
            Self::SendBatchCandidateRefreshReturn => "send_batch_candidate_refresh_return",
            Self::CandidateRefreshReturn => "candidate_refresh_return",
            Self::CandidateShown => "candidate_shown",
            Self::CandidateRefreshTextComposition => "candidate_refresh_text_composition",
            Self::CandidateRefreshLabelText => "candidate_refresh_label_text",
            Self::CandidateRefreshCursorWorkAreaMeasure => {
                "candidate_refresh_cursor_work_area_measure"
            }
            Self::CandidateRefreshChildLayout => "candidate_refresh_child_layout",
            Self::CandidateRefreshChildSetWindowPos => "candidate_refresh_child_set_window_pos",
            Self::CandidateRefreshPopupPresent => "candidate_refresh_popup_present",
            Self::CandidateRefreshPopupSetWindowPos => "candidate_refresh_popup_set_window_pos",
            Self::CandidateRefreshShownDiagnosticPids => "candidate_refresh_shown_diagnostic_pids",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::platform::windows) enum ModeState {
    Chinese,
    English,
    CompatibilityOn,
    CompatibilityOff,
    CompatibilityUnavailable,
    Enabled,
    Disabled,
    Locked,
    Unlocked,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::platform::windows) enum ForegroundState {
    Eligible,
    Excluded,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::platform::windows) enum FocusState {
    StrictEditable,
    StrictIneligible,
    StrictUnavailable,
    StrictTimeout,
    StrictNoTarget,
    CompatibilityEditable,
    CompatibilityIneligible,
    CompatibilityUnavailable,
    CompatibilityTimeout,
    CompatibilityNoTarget,
    GuardHeld,
    FreshPassThrough,
    Recovered,
    Blocked,
    Excluded,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::platform::windows) enum SendState {
    Sent,
    TooLarge,
    AllocationFailed,
    Cancelled,
    Stale,
    Partial,
    NoEventsAccepted,
    Excluded,
    ExclusionUnavailable,
}
