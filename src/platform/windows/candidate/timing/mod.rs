use std::time::{Duration, Instant};

use super::super::diagnostics::{Event, Session};

const PHASE_COUNT: usize = 8;
const PHASE_REPORT_THRESHOLD: Duration = Duration::from_millis(16);

#[repr(usize)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RefreshPhase {
    TextComposition,
    LabelText,
    CursorWorkAreaMeasure,
    ChildLayout,
    PopupPresent,
    ShownDiagnosticPids,
    ChildSetWindowPos,
    PopupSetWindowPos,
}

impl RefreshPhase {
    fn index(self) -> usize {
        self as usize
    }

    fn event(self) -> Event {
        match self {
            Self::TextComposition => Event::CandidateRefreshTextComposition,
            Self::LabelText => Event::CandidateRefreshLabelText,
            Self::CursorWorkAreaMeasure => Event::CandidateRefreshCursorWorkAreaMeasure,
            Self::ChildLayout => Event::CandidateRefreshChildLayout,
            Self::ChildSetWindowPos => Event::CandidateRefreshChildSetWindowPos,
            Self::PopupPresent => Event::CandidateRefreshPopupPresent,
            Self::PopupSetWindowPos => Event::CandidateRefreshPopupSetWindowPos,
            Self::ShownDiagnosticPids => Event::CandidateRefreshShownDiagnosticPids,
        }
    }
}

const REFRESH_PHASES: [RefreshPhase; PHASE_COUNT] = [
    RefreshPhase::TextComposition,
    RefreshPhase::LabelText,
    RefreshPhase::CursorWorkAreaMeasure,
    RefreshPhase::ChildLayout,
    RefreshPhase::ChildSetWindowPos,
    RefreshPhase::PopupPresent,
    RefreshPhase::PopupSetWindowPos,
    RefreshPhase::ShownDiagnosticPids,
];

#[derive(Clone, Copy, Default)]
struct PhaseTimings {
    durations: [Option<Duration>; PHASE_COUNT],
}

impl PhaseTimings {
    fn record(&mut self, phase: RefreshPhase, duration: Duration) {
        self.durations[phase.index()] = Some(duration);
    }

    fn reportable(&self, total: Duration) -> impl Iterator<Item = (Event, Duration)> + '_ {
        REFRESH_PHASES.into_iter().filter_map(move |phase| {
            if total < PHASE_REPORT_THRESHOLD {
                return None;
            }
            self.durations[phase.index()].map(|duration| (phase.event(), duration))
        })
    }
}

pub(super) struct RefreshTiming {
    session_id: u64,
    started: Instant,
    phases: PhaseTimings,
}

impl RefreshTiming {
    pub(super) fn start(session_id: u64) -> Self {
        Self {
            session_id,
            started: Instant::now(),
            phases: PhaseTimings::default(),
        }
    }

    pub(super) fn session_id(&self) -> u64 {
        self.session_id
    }

    pub(super) fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    pub(super) fn observe_phases(&self, session: &Session, total: Duration) {
        for (event, duration) in self.phases.reportable(total) {
            session.observe(event, None, None, duration);
        }
    }
}

pub(super) fn measure<T>(
    timing: Option<&mut RefreshTiming>,
    phase: RefreshPhase,
    operation: impl FnOnce(Option<&mut RefreshTiming>) -> T,
) -> T {
    match timing {
        Some(timing) => {
            let started = Instant::now();
            let result = operation(Some(&mut *timing));
            timing.phases.record(phase, started.elapsed());
            result
        }
        None => operation(None),
    }
}

#[cfg(test)]
mod tests;
