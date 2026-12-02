use std::time::Duration;

use crate::platform::windows::diagnostics::Event;

use super::{PhaseTimings, RefreshPhase, measure};

#[test]
fn phase_filter_preserves_fixed_order_for_recorded_samples() {
    let mut phases = PhaseTimings::default();
    for phase in [
        RefreshPhase::TextComposition,
        RefreshPhase::LabelText,
        RefreshPhase::CursorWorkAreaMeasure,
        RefreshPhase::ChildLayout,
        RefreshPhase::PopupPresent,
        RefreshPhase::ShownDiagnosticPids,
    ] {
        phases.record(phase, Duration::from_micros(1));
    }

    let reported = phases
        .reportable(Duration::from_millis(16))
        .collect::<Vec<_>>();
    assert_eq!(reported.len(), 6);
    assert_eq!(reported[0].0, Event::CandidateRefreshTextComposition);
    assert_eq!(reported[5].0, Event::CandidateRefreshShownDiagnosticPids);
}

#[test]
fn phase_filter_keeps_only_the_recorded_popup_present_sample() {
    let mut phases = PhaseTimings::default();
    phases.record(RefreshPhase::PopupPresent, Duration::from_micros(31));

    assert_eq!(
        phases.reportable(Duration::from_millis(15)).count(),
        0,
        "fast refresh should retain only its total timing"
    );
    assert_eq!(
        phases
            .reportable(Duration::from_millis(16))
            .collect::<Vec<_>>(),
        vec![(
            Event::CandidateRefreshPopupPresent,
            Duration::from_micros(31),
        )]
    );
}

#[test]
fn timing_measure_runs_the_operation_without_a_diagnostics_session() {
    let mut timing = None;
    let mut calls = 0;
    let result = measure(&mut timing, RefreshPhase::TextComposition, || {
        calls += 1;
        42
    });

    assert_eq!(result, 42);
    assert_eq!(calls, 1);
    assert!(timing.is_none());
}
