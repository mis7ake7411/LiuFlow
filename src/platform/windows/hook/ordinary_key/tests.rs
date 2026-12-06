use super::super::super::{
    commit_queue::PendingCommit,
    input::{
        focus::{FocusObservation, FocusTarget},
        keyboard::KeyboardEventOrigin,
    },
    runtime::{Runtime, test_runtime},
};
use super::*;
use liuflow::core::{dictionary::Dictionary, engine::Engine};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_OEM_PERIOD;

fn enabled_period_runtime() -> Runtime {
    let mut runtime = test_runtime();
    runtime.engine = Engine::new(
        Dictionary::from_json_str(r#"{"chardefs":{".":["點"]}}"#)
            .expect("period test dictionary should be valid"),
    );
    runtime.engine.set_enabled(true);
    runtime
}

fn event() -> KeydownMetadata {
    KeydownMetadata {
        scan_code: 0,
        flags: 0,
        time: 100,
    }
}

#[test]
fn ordinary_character_keydown_updates_composition_and_swallows_key() {
    let mut runtime = enabled_period_runtime();
    let target = FocusTarget::win32(1, 2, 3);

    assert!(handle_keydown_with_focus(
        &mut runtime,
        VK_OEM_PERIOD as u32,
        event(),
        KeyboardEventOrigin::Physical,
        || FocusObservation::Editable(target),
        || Some(target),
    ));

    assert_eq!(runtime.engine.code(), Some("."));
    assert_eq!(runtime.target, Some(target));
    assert!(runtime.swallowed_keys[VK_OEM_PERIOD as usize]);
}

#[test]
fn guarded_custom_field_composes_the_first_key_and_keeps_it_for_the_next_lookup() {
    let mut runtime = test_runtime();
    runtime.engine =
        Engine::new(Dictionary::from_json_str(r#"{"chardefs":{"a":["甲"],"ab":["乙"]}}"#).unwrap());
    runtime.engine.set_enabled(true);
    let target = FocusTarget::compatibility(1, 2, 3, 9);

    for (key, code, candidate) in [(b'A', "a", "甲"), (b'B', "ab", "乙")] {
        assert!(handle_keydown_with_focus(
            &mut runtime,
            key.into(),
            event(),
            KeyboardEventOrigin::Physical,
            || FocusObservation::Editable(target),
            || Some(target),
        ));
        assert!(super::super::game_mode::release_key(
            &mut runtime,
            key.into()
        ));
        assert_eq!(runtime.target, Some(target));
        assert_eq!(runtime.engine.code(), Some(code));
        assert_eq!(runtime.engine.candidates().unwrap(), &[candidate]);
    }
}

#[test]
fn commit_keydown_rechecks_focus_before_enqueueing_text() {
    let mut runtime = enabled_period_runtime();
    let target = FocusTarget::win32(1, 2, 3);
    let changed_target = FocusTarget::win32(1, 4, 3);

    assert!(handle_keydown_with_focus(
        &mut runtime,
        VK_OEM_PERIOD as u32,
        event(),
        KeyboardEventOrigin::Physical,
        || FocusObservation::Editable(target),
        || Some(target),
    ));
    assert!(handle_keydown_with_focus(
        &mut runtime,
        b'0' as u32,
        event(),
        KeyboardEventOrigin::Physical,
        || FocusObservation::Editable(target),
        || Some(changed_target),
    ));

    assert_eq!(runtime.engine.code(), None);
    assert!(runtime.pending_commits.is_empty());
    assert_eq!(runtime.status, "送字前焦點已變更，已取消且未重送。");
}

#[test]
fn commit_keydown_queues_text_once_and_keyup_clears_its_swallow_marker() {
    let mut runtime = enabled_period_runtime();
    let target = FocusTarget::win32(1, 2, 3);
    let earlier_target = FocusTarget::win32(4, 5, 6);
    runtime
        .pending_commits
        .enqueue_with_diagnostic_timing(
            PendingCommit {
                target: earlier_target,
                text: "先前佇列項目".to_owned(),
            },
            None,
            || Ok(()),
        )
        .expect("seed an earlier queued commit without posting a window message");

    assert!(handle_keydown_with_focus(
        &mut runtime,
        VK_OEM_PERIOD as u32,
        event(),
        KeyboardEventOrigin::Physical,
        || FocusObservation::Editable(target),
        || Some(target),
    ));
    assert!(handle_keydown_with_focus(
        &mut runtime,
        b'0' as u32,
        event(),
        KeyboardEventOrigin::Physical,
        || FocusObservation::Editable(target),
        || Some(target),
    ));

    let (earlier, _) = runtime
        .pending_commits
        .pop_front_with_diagnostic_timing()
        .expect("earlier pending commit");
    assert_eq!(earlier.target, earlier_target);
    assert_eq!(earlier.text, "先前佇列項目");
    let (selected, _) = runtime
        .pending_commits
        .pop_front_with_diagnostic_timing()
        .expect("ordinary keydown commit");
    assert_eq!(selected.target, target);
    assert_eq!(selected.text, "點");
    assert!(runtime.pending_commits.is_empty());

    assert!(handle_keydown_with_focus(
        &mut runtime,
        b'0' as u32,
        event(),
        KeyboardEventOrigin::Physical,
        || panic!("a swallowed key repeat must not probe focus"),
        || panic!("a swallowed key repeat must not recheck the target"),
    ));
    assert!(runtime.pending_commits.is_empty());
    assert!(runtime.swallowed_keys[b'0' as usize]);

    assert!(super::super::game_mode::release_key(
        &mut runtime,
        b'0' as u32
    ));
    assert!(!runtime.swallowed_keys[b'0' as usize]);
    assert!(!handle_keydown_with_focus(
        &mut runtime,
        b'0' as u32,
        event(),
        KeyboardEventOrigin::Physical,
        || panic!("a fresh non-composition key should not probe focus"),
        || panic!("a fresh non-composition key should not recheck the target"),
    ));
    assert!(runtime.pending_commits.is_empty());
}
