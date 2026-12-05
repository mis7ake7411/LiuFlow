use std::time::Duration;

use crate::platform::windows::diagnostics::Event;

use super::{PhaseTimings, RefreshPhase, RefreshTiming, measure};

#[test]
fn phase_filter_preserves_fixed_order_for_recorded_samples() {
    let mut phases = PhaseTimings::default();
    for phase in [
        RefreshPhase::TextComposition,
        RefreshPhase::LabelText,
        RefreshPhase::CursorWorkAreaMeasure,
        RefreshPhase::ChildLayout,
        RefreshPhase::ChildSetWindowPos,
        RefreshPhase::PopupPresent,
        RefreshPhase::PopupSetWindowPos,
        RefreshPhase::ShownDiagnosticPids,
    ] {
        phases.record(phase, Duration::from_micros(1));
    }

    let reported = phases
        .reportable(Duration::from_millis(16))
        .collect::<Vec<_>>();
    assert_eq!(
        reported.iter().map(|(event, _)| *event).collect::<Vec<_>>(),
        [
            Event::CandidateRefreshTextComposition,
            Event::CandidateRefreshLabelText,
            Event::CandidateRefreshCursorWorkAreaMeasure,
            Event::CandidateRefreshChildLayout,
            Event::CandidateRefreshChildSetWindowPos,
            Event::CandidateRefreshPopupPresent,
            Event::CandidateRefreshPopupSetWindowPos,
            Event::CandidateRefreshShownDiagnosticPids,
        ]
    );
}

#[test]
fn matching_child_and_popup_geometry_records_no_native_timings() {
    use windows_sys::Win32::Foundation::POINT;

    let hidden = super::super::tests::HiddenCandidateLabel::new();
    let geometry = super::super::popup_geometry(
        super::super::DEFAULT_POPUP_WIDTH,
        super::super::DEFAULT_ZOOM_STEPS,
    );
    let position = POINT { x: 40, y: 60 };
    assert!(!super::super::resize_label_for_geometry(
        hidden.window,
        hidden.label,
        geometry,
        None,
    ));
    assert!(super::super::present_popup_if_needed(
        hidden.window,
        Some(position),
        geometry,
        None,
    ));
    assert!(!super::super::present_popup_if_needed(
        hidden.window,
        Some(position),
        geometry,
        None,
    ));

    let mut timing = Some(RefreshTiming::start(1));
    assert!(!measure(
        timing.as_mut(),
        RefreshPhase::ChildLayout,
        |native_timing| super::super::resize_label_for_geometry(
            hidden.window,
            hidden.label,
            geometry,
            native_timing,
        ),
    ));
    assert!(!measure(
        timing.as_mut(),
        RefreshPhase::PopupPresent,
        |native_timing| super::super::present_popup_if_needed(
            hidden.window,
            Some(position),
            geometry,
            native_timing,
        ),
    ));

    let reported = timing
        .as_ref()
        .unwrap()
        .phases
        .reportable(Duration::from_millis(16))
        .collect::<Vec<_>>();
    assert_eq!(
        reported.iter().map(|(event, _)| *event).collect::<Vec<_>>(),
        [
            Event::CandidateRefreshChildLayout,
            Event::CandidateRefreshPopupPresent,
        ]
    );
}

#[test]
fn phase_filter_keeps_recorded_popup_and_native_samples_separate() {
    let mut phases = PhaseTimings::default();
    phases.record(RefreshPhase::PopupPresent, Duration::from_micros(31));
    phases.record(RefreshPhase::PopupSetWindowPos, Duration::from_micros(7));

    assert_eq!(
        phases.reportable(Duration::from_millis(15)).count(),
        0,
        "fast refresh should retain only its total timing"
    );
    assert_eq!(
        phases
            .reportable(Duration::from_millis(16))
            .collect::<Vec<_>>(),
        vec![
            (
                Event::CandidateRefreshPopupPresent,
                Duration::from_micros(31),
            ),
            (
                Event::CandidateRefreshPopupSetWindowPos,
                Duration::from_micros(7),
            ),
        ]
    );
}

#[test]
fn timing_measure_runs_the_operation_without_a_diagnostics_session() {
    let mut calls = 0;
    let result = measure(None, RefreshPhase::TextComposition, |_| {
        calls += 1;
        42
    });

    assert_eq!(result, 42);
    assert_eq!(calls, 1);
}
