use super::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_SPACE;

fn lock_focus(foreground: HWND) -> Option<FocusTarget> {
    Some(FocusTarget::win32(foreground, foreground, 1))
}

fn feed_game_mode_unlock(
    recognizer: &mut GameModeCommandRecognizer,
    foreground: HWND,
    input: &str,
) -> bool {
    input.chars().fold(false, |matched, character| {
        let virtual_key = character.to_ascii_uppercase() as u16;
        let unlocked = recognizer.observe_unlock_keydown(
            foreground,
            virtual_key,
            Key::Character(character),
            true,
        );
        recognizer.release_key(virtual_key);
        unlocked || matched
    })
}

#[test]
fn game_mode_unlock_recognizes_ascii_case_insensitive_bounded_suffix() {
    let mut recognizer = GameModeCommandRecognizer::default();

    assert!(feed_game_mode_unlock(&mut recognizer, 1, "game,,,unlock"));
    assert!(!feed_game_mode_unlock(&mut recognizer, 1, "unlock"));
    assert!(feed_game_mode_unlock(&mut recognizer, 1, ",,,UNLOCK"));
    assert!(feed_game_mode_unlock(&mut recognizer, 1, ",,,UnLoCk"));

    for _ in 0..100 {
        recognizer.observe_unlock_keydown(1, 'X' as u16, Key::Character('x'), true);
        recognizer.release_key('X' as u16);
    }
    assert!(recognizer.suffix.len() <= GAME_MODE_UNLOCK_SUFFIX.len());
}

#[test]
fn game_mode_unlock_does_not_span_foreground_windows_or_unrelated_keys() {
    let mut recognizer = GameModeCommandRecognizer::default();

    assert!(!feed_game_mode_unlock(&mut recognizer, 1, ",,,un"));
    assert!(!feed_game_mode_unlock(&mut recognizer, 2, "lock"));
    assert!(!feed_game_mode_unlock(&mut recognizer, 2, ",,,un"));
    assert!(!recognizer.observe_unlock_keydown(2, VK_SPACE, Key::Space, true));
    assert!(!feed_game_mode_unlock(&mut recognizer, 2, "lock"));
    assert!(!feed_game_mode_unlock(&mut recognizer, 2, ",,,un"));
    assert!(!recognizer.observe_unlock_keydown(2, 'L' as u16, Key::Character('l'), false));
    assert!(!feed_game_mode_unlock(&mut recognizer, 2, "lock"));
    assert!(!feed_game_mode_unlock(&mut recognizer, 2, ",,,un"));
    assert!(!recognizer.observe_unlock_keydown(2, 'L' as u16, Key::Shortcut, true));
    assert!(!feed_game_mode_unlock(&mut recognizer, 2, "lock"));
    assert!(feed_game_mode_unlock(&mut recognizer, 2, ",,,unlock"));
}

#[test]
fn game_mode_lock_recognizes_suffix_after_immediate_long_window_alias() {
    for (trigger, suffix) in [('l', "ock"), ('L', "OCK"), ('L', "oCk")] {
        let mut recognizer = GameModeCommandRecognizer::default();
        assert!(recognizer.begin_lock_suffix(
            1,
            lock_focus(1),
            Key::Character(trigger),
            'L' as u16
        ));
        recognizer.release_key('L' as u16);

        let matched = suffix.chars().fold(false, |matched, character| {
            let virtual_key = character.to_ascii_uppercase() as u16;
            let locked = recognizer.observe_lock_suffix_keydown(
                1,
                lock_focus(1),
                virtual_key,
                Key::Character(character),
                true,
            );
            recognizer.release_key(virtual_key);
            locked || matched
        });
        assert!(matched, "{trigger}{suffix}");
    }
}

#[test]
fn game_mode_lock_requires_each_suffix_key_to_be_consumed_in_same_window() {
    let mut recognizer = GameModeCommandRecognizer::default();
    assert!(recognizer.begin_lock_suffix(1, lock_focus(1), Key::Character('l'), 'L' as u16));
    recognizer.release_key('L' as u16);

    assert!(!recognizer.observe_lock_suffix_keydown(
        1,
        lock_focus(1),
        'O' as u16,
        Key::Character('o'),
        false
    ));
    assert!(!recognizer.observe_lock_suffix_keydown(
        1,
        lock_focus(1),
        'C' as u16,
        Key::Character('c'),
        true
    ));
    assert!(!recognizer.observe_lock_suffix_keydown(
        1,
        lock_focus(1),
        'K' as u16,
        Key::Character('k'),
        true
    ));

    assert!(recognizer.begin_lock_suffix(1, lock_focus(1), Key::Character('l'), 'L' as u16));
    recognizer.release_key('L' as u16);
    assert!(!recognizer.observe_lock_suffix_keydown(
        2,
        lock_focus(2),
        'O' as u16,
        Key::Character('o'),
        true
    ));
    assert!(!recognizer.observe_lock_suffix_keydown(
        2,
        lock_focus(2),
        'C' as u16,
        Key::Character('c'),
        true
    ));
    assert!(!recognizer.observe_lock_suffix_keydown(
        2,
        lock_focus(2),
        'K' as u16,
        Key::Character('k'),
        true
    ));
}

#[test]
fn game_mode_lock_recognizes_suffix_in_keydown_order_across_rollover() {
    let mut recognizer = GameModeCommandRecognizer::default();
    assert!(recognizer.begin_lock_suffix(1, lock_focus(1), Key::Character('l'), 'L' as u16));

    assert!(!recognizer.observe_lock_suffix_keydown(
        1,
        lock_focus(1),
        'O' as u16,
        Key::Character('o'),
        true
    ));
    assert!(!recognizer.observe_lock_suffix_keydown(
        1,
        lock_focus(1),
        'C' as u16,
        Key::Character('c'),
        true
    ));
    assert!(recognizer.observe_lock_suffix_keydown(
        1,
        lock_focus(1),
        'K' as u16,
        Key::Character('k'),
        true
    ));

    recognizer.release_key('O' as u16);
    recognizer.release_key('L' as u16);
    recognizer.release_key('K' as u16);
    recognizer.release_key('C' as u16);
    assert!(!recognizer.is_lock_pending());
}

#[test]
fn game_mode_lock_ignores_repeated_keydowns_until_the_physical_key_is_released() {
    let mut recognizer = GameModeCommandRecognizer::default();
    assert!(recognizer.begin_lock_suffix(1, lock_focus(1), Key::Character('l'), 'L' as u16));
    recognizer.release_key('L' as u16);

    assert!(!recognizer.observe_lock_suffix_keydown(
        1,
        lock_focus(1),
        'O' as u16,
        Key::Character('o'),
        true
    ));
    assert!(!recognizer.observe_lock_suffix_keydown(
        1,
        lock_focus(1),
        'O' as u16,
        Key::Character('o'),
        true
    ));
    recognizer.release_key('O' as u16);
    assert!(!recognizer.observe_lock_suffix_keydown(
        1,
        lock_focus(1),
        'C' as u16,
        Key::Character('c'),
        true
    ));
    recognizer.release_key('C' as u16);
    assert!(recognizer.observe_lock_suffix_keydown(
        1,
        lock_focus(1),
        'K' as u16,
        Key::Character('k'),
        true
    ));
}

#[test]
fn focus_change_cancels_lock_and_passes_unconsumed_suffix_to_new_host() {
    let mut recognizer = GameModeCommandRecognizer::default();
    assert!(recognizer.begin_lock_suffix(1, lock_focus(1), Key::Character('l'), 'L' as u16));
    recognizer.release_key('L' as u16);

    assert!(!recognizer.observe_lock_suffix_keydown(
        2,
        lock_focus(2),
        'O' as u16,
        Key::Character('o'),
        false
    ));
    assert!(!recognizer.observe_lock_suffix_keydown(
        2,
        lock_focus(2),
        'C' as u16,
        Key::Character('c'),
        false
    ));
    assert!(!recognizer.observe_lock_suffix_keydown(
        2,
        lock_focus(2),
        'K' as u16,
        Key::Character('k'),
        false
    ));
    assert!(!recognizer.is_lock_pending());
}

#[test]
fn editable_focus_change_within_foreground_cancels_lock_suffix() {
    let mut recognizer = GameModeCommandRecognizer::default();
    let initial_focus = Some(FocusTarget::win32(1, 2, 3));
    let changed_focus = Some(FocusTarget::win32(1, 4, 3));
    assert!(recognizer.begin_lock_suffix(1, initial_focus, Key::Character('l'), 'L' as u16));
    recognizer.release_key('L' as u16);

    assert!(!recognizer.observe_lock_suffix_keydown(
        1,
        changed_focus,
        'O' as u16,
        Key::Character('o'),
        true
    ));
    assert!(!recognizer.is_lock_pending());
}

#[test]
fn game_mode_unlock_recognizes_keydown_order_across_rollover() {
    let mut recognizer = GameModeCommandRecognizer::default();
    assert!(!feed_game_mode_unlock(&mut recognizer, 1, ",,,"));

    assert!(!recognizer.observe_unlock_keydown(1, 'U' as u16, Key::Character('u'), true));
    assert!(!recognizer.observe_unlock_keydown(1, 'N' as u16, Key::Character('n'), true));
    assert!(!recognizer.observe_unlock_keydown(1, 'L' as u16, Key::Character('l'), true));
    assert!(!recognizer.observe_unlock_keydown(1, 'O' as u16, Key::Character('o'), true));
    assert!(!recognizer.observe_unlock_keydown(1, 'C' as u16, Key::Character('c'), true));
    assert!(recognizer.observe_unlock_keydown(1, 'K' as u16, Key::Character('k'), true));

    for key in ['O', 'U', 'C', 'N', 'K', 'L'] {
        recognizer.release_key(key as u16);
    }
}

#[test]
fn game_mode_unlock_ignores_repeated_keydowns_until_the_physical_key_is_released() {
    let mut recognizer = GameModeCommandRecognizer::default();
    assert!(!feed_game_mode_unlock(&mut recognizer, 1, ",,,"));

    assert!(!recognizer.observe_unlock_keydown(1, 'U' as u16, Key::Character('u'), true));
    assert!(!recognizer.observe_unlock_keydown(1, 'U' as u16, Key::Character('u'), true));
    recognizer.release_key('U' as u16);
    assert!(!recognizer.observe_unlock_keydown(1, 'N' as u16, Key::Character('n'), true));
    recognizer.release_key('N' as u16);
    assert!(!recognizer.observe_unlock_keydown(1, 'L' as u16, Key::Character('l'), true));
    recognizer.release_key('L' as u16);
    assert!(!recognizer.observe_unlock_keydown(1, 'O' as u16, Key::Character('o'), true));
    recognizer.release_key('O' as u16);
    assert!(!recognizer.observe_unlock_keydown(1, 'C' as u16, Key::Character('c'), true));
    recognizer.release_key('C' as u16);
    assert!(recognizer.observe_unlock_keydown(1, 'K' as u16, Key::Character('k'), true));
}

#[test]
fn game_mode_disables_both_input_mode_shortcuts() {
    assert!(mode_switch_allowed(true, false));
    assert!(!mode_switch_allowed(false, false));
    assert!(!mode_switch_allowed(true, true));
}
