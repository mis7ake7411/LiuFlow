use super::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{KEYBDINPUT, KEYEVENTF_UNICODE};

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
