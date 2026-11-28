use super::*;
use liuflow::core::dictionary::Dictionary;

#[test]
fn shift_tap_with_changed_composition_focus_cancels_without_switching_mode() {
    let target = FocusTarget {
        foreground: 1,
        focus: 2,
        process_id: 3,
        uia_token: None,
    };
    let changed = FocusTarget { focus: 4, ..target };

    assert_eq!(
        shift_toggle_decision(true, Some(target), Some(changed)),
        ShiftToggleDecision::CancelComposition
    );
    assert_eq!(
        shift_toggle_decision(true, Some(target), Some(target)),
        ShiftToggleDecision::ToggleMode
    );
    assert_eq!(
        shift_toggle_decision(false, None, None),
        ShiftToggleDecision::ToggleMode
    );
    assert_eq!(
        shift_toggle_decision(true, None, None),
        ShiftToggleDecision::CancelComposition
    );
}

#[test]
fn ctrl_space_mode_switch_discards_raw_code_and_clears_composition() {
    let dictionary = Dictionary::from_json_str(r#"{"chardefs":{"a":["啊"]}}"#)
        .expect("test dictionary should be valid");
    let mut engine = Engine::new(dictionary);
    engine.set_enabled(true);
    assert_eq!(engine.process(Key::Character('a')), Action::Updated);
    assert_eq!(engine.code(), Some("a"));
    let target = FocusTarget {
        foreground: 1,
        focus: 2,
        process_id: 3,
        uia_token: None,
    };

    assert_eq!(
        apply_ctrl_space_mode_switch(&mut engine, Some(target), Some(target)),
        CtrlSpaceModeSwitchOutcome::Toggled
    );
    assert_eq!(engine.mode(), Mode::English);
    assert_eq!(engine.code(), None);
}

#[test]
fn ctrl_space_cancels_composition_without_switching_after_focus_changes() {
    let dictionary = Dictionary::from_json_str(r#"{"chardefs":{"a":["啊"]}}"#)
        .expect("test dictionary should be valid");
    let mut engine = Engine::new(dictionary);
    engine.set_enabled(true);
    assert_eq!(engine.process(Key::Character('a')), Action::Updated);
    let target = FocusTarget {
        foreground: 1,
        focus: 2,
        process_id: 3,
        uia_token: None,
    };
    let changed_target = FocusTarget { focus: 4, ..target };

    assert_eq!(
        apply_ctrl_space_mode_switch(&mut engine, Some(target), Some(changed_target)),
        CtrlSpaceModeSwitchOutcome::CancelledComposition
    );
    assert_eq!(engine.mode(), Mode::Chinese);
    assert_eq!(engine.code(), None);
}
