use super::*;
use std::cell::{Cell, RefCell};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{KEYBDINPUT, KEYEVENTF_UNICODE};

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
    send_prepared_with_timing(
        expected_target,
        prepared,
        rules,
        current_policy,
        current_focus,
        still_current,
        current_compatibility_epoch,
        None,
        inject,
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
    let prepared = prepare_text(text).map_err(SendError::Preparation)?;
    send_prepared_with(
        expected_target,
        &prepared,
        rules,
        current_policy,
        current_focus,
        || true,
        || None,
        inject,
    )
}

fn target() -> FocusTarget {
    FocusTarget::win32(1, 2, 3)
}

fn rules() -> ExclusionRules {
    ExclusionRules::new(&["blocked-app.exe".to_owned()], &[])
}

#[test]
fn excluded_unavailable_and_stale_targets_never_inject() {
    for decision in [
        ExclusionDecision::Excluded(ExclusionReason::Process),
        ExclusionDecision::Unavailable,
    ] {
        let mut injections = 0;
        let result = send_text_with(
            target(),
            "text",
            &rules(),
            |_| decision,
            || Some(target()),
            |_| {
                injections += 1;
                1
            },
        );
        match (decision, result) {
            (ExclusionDecision::Excluded(expected), Err(SendError::Excluded(actual))) => {
                assert_eq!(actual, expected);
            }
            (ExclusionDecision::Unavailable, Err(SendError::ExclusionUnavailable)) => {}
            (decision, result) => panic!("unexpected result for {decision:?}: {result:?}"),
        }
        assert_eq!(
            injections, 0,
            "policy rejection must happen before injection"
        );
    }

    let mut injections = 0;
    let result = send_text_with(
        target(),
        "text",
        &rules(),
        |_| ExclusionDecision::Allowed,
        || Some(FocusTarget::win32(1, 4, 3)),
        |_| {
            injections += 1;
            1
        },
    );
    assert!(matches!(result, Err(SendError::StaleTarget)));
    assert_eq!(
        injections, 0,
        "stale focus must be rejected before injection"
    );
}

#[test]
fn allowed_text_injects_utf16_units_with_unicode_keyups() {
    let mut observed = None;
    let result = send_text_with(
        target(),
        "😀",
        &rules(),
        |_| ExclusionDecision::Allowed,
        || Some(target()),
        |inputs| {
            observed = Some(
                inputs
                    .iter()
                    .map(|input| unsafe { input.Anonymous.ki })
                    .collect::<Vec<KEYBDINPUT>>(),
            );
            inputs.len() as u32
        },
    );

    assert!(result.is_ok());
    let events = observed.expect("allowed text should be injected once");
    assert_eq!(events.len(), 4);
    assert_eq!(
        events.iter().map(|event| event.wScan).collect::<Vec<_>>(),
        [0xD83D, 0xD83D, 0xDE00, 0xDE00]
    );
    assert_eq!(
        events.iter().map(|event| event.dwFlags).collect::<Vec<_>>(),
        [
            KEYEVENTF_UNICODE,
            KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
            KEYEVENTF_UNICODE,
            KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
        ]
    );
    assert!(
        events
            .iter()
            .all(|event| event.dwExtraInfo == INJECTION_TAG)
    );
}

#[test]
fn partial_send_is_reported_without_retry() {
    let mut injections = 0;
    let result = send_text_with(
        target(),
        "x",
        &rules(),
        |_| ExclusionDecision::Allowed,
        || Some(target()),
        |inputs| {
            injections += 1;
            inputs.len() as u32 - 1
        },
    );

    assert!(matches!(result, Err(SendError::Partial(1, 2))));
    assert_eq!(injections, 1);
}

#[test]
fn diagnostic_timing_omits_send_input_when_a_pre_send_guard_fails() {
    let prepared = prepare_text("x").expect("text should prepare");
    let mut timings = SendTimings::default();
    let mut injections = 0;

    let result = send_prepared_with_timing(
        target(),
        &prepared,
        &rules(),
        |_| ExclusionDecision::Excluded(ExclusionReason::Process),
        || Some(target()),
        || true,
        || None,
        Some(&mut timings),
        |_| {
            injections += 1;
            prepared.event_count
        },
    );

    assert!(matches!(result, Err(SendError::Excluded(_))));
    assert_eq!(injections, 0);
    assert!(timings.guard.is_some());
    assert!(timings.send_input.is_none());
}

#[test]
fn diagnostic_timing_records_an_invoked_send_input_even_when_it_accepts_zero() {
    let prepared = prepare_text("x").expect("text should prepare");
    let mut timings = SendTimings::default();
    let mut injections = 0;

    let result = send_prepared_with_timing(
        target(),
        &prepared,
        &rules(),
        |_| ExclusionDecision::Allowed,
        || Some(target()),
        || true,
        || None,
        Some(&mut timings),
        |_| {
            injections += 1;
            0
        },
    );

    assert!(matches!(result, Err(SendError::Partial(0, 2))));
    assert_eq!(injections, 1);
    assert!(timings.guard.is_some());
    assert!(timings.send_input.is_some());
}

#[test]
fn prepared_text_preserves_braces_tabs_line_feed_and_emoji() {
    let prepared = prepare_text("{wait}\t\n😀").expect("text should prepare");
    let events = prepared
        .inputs
        .iter()
        .map(|input| unsafe { input.Anonymous.ki })
        .collect::<Vec<KEYBDINPUT>>();

    assert_eq!(prepared.event_count, 20);
    assert_eq!(events.len(), 20);
    assert_eq!(
        events.iter().map(|event| event.wScan).collect::<Vec<_>>(),
        [
            0x007B, 0x007B, 0x0077, 0x0077, 0x0061, 0x0061, 0x0069, 0x0069, 0x0074, 0x0074, 0x007D,
            0x007D, 0x0009, 0x0009, 0x000A, 0x000A, 0xD83D, 0xD83D, 0xDE00, 0xDE00,
        ]
    );
}

#[test]
fn event_count_overflow_is_rejected_without_allocating() {
    let overflowing_utf16_len = usize::MAX / 2 + 1;
    assert_eq!(
        checked_event_count(overflowing_utf16_len),
        Err(PreparationError::TooLarge)
    );
}

#[test]
fn empty_text_prepares_zero_events() {
    let prepared = prepare_text("").expect("empty text should prepare");

    assert_eq!(prepared.event_count, 0);
    assert!(prepared.inputs.is_empty());
}

#[test]
fn prepared_send_runs_final_guard_after_policy_and_focus_queries() {
    let prepared = prepare_text("x").expect("text should prepare");
    let still_valid = Cell::new(true);
    let queries = RefCell::new(Vec::new());
    let mut injections = 0;
    let result = send_prepared_with(
        target(),
        &prepared,
        &rules(),
        |_| {
            queries.borrow_mut().push("policy");
            still_valid.set(false);
            ExclusionDecision::Allowed
        },
        || {
            queries.borrow_mut().push("focus");
            Some(target())
        },
        || {
            queries.borrow_mut().push("guard");
            still_valid.get()
        },
        || None,
        |_| {
            injections += 1;
            2
        },
    );

    assert!(matches!(result, Err(SendError::Cancelled)));
    assert_eq!(*queries.borrow(), ["policy", "focus", "guard"]);
    assert_eq!(injections, 0);
}

#[test]
fn prepared_send_rejects_stale_compatibility_epoch_or_route_before_injection() {
    let expected = FocusTarget::compatibility(1, 2, 3, 7);
    let prepared = prepare_text("x").expect("text should prepare");

    for (current_focus, current_epoch, stale_epoch) in [
        (expected, Some(8), true),
        (FocusTarget::win32(1, 2, 3), Some(7), false),
    ] {
        let mut injections = 0;
        let result = send_prepared_with(
            expected,
            &prepared,
            &rules(),
            |_| ExclusionDecision::Allowed,
            || Some(current_focus),
            || true,
            || current_epoch,
            |_| {
                injections += 1;
                prepared.event_count
            },
        );

        if stale_epoch {
            assert!(matches!(result, Err(SendError::Cancelled)));
        } else {
            assert!(matches!(result, Err(SendError::StaleTarget)));
        }
        assert_eq!(injections, 0);
    }
}

#[test]
fn prepared_text_returns_from_a_worker_thread_within_the_bound() {
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    let worker = std::thread::spawn(move || {
        sender
            .send(prepare_text("worker😀"))
            .expect("receiver should remain available");
    });

    let prepared = receiver
        .recv_timeout(std::time::Duration::from_secs(2))
        .expect("worker should prepare text before timeout")
        .expect("text should prepare");
    worker.join().expect("worker should complete");
    assert_eq!(prepared.event_count, 16);
}
