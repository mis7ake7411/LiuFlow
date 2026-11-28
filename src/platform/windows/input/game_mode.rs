use super::super::runtime::FocusTarget;
use liuflow::core::engine::Key;
use windows_sys::Win32::{Foundation::HWND, UI::Input::KeyboardAndMouse::VK_SPACE};

const GAME_MODE_LOCK_SEQUENCE: &str = ",,,lock";
pub(super) const GAME_MODE_UNLOCK_SUFFIX: &str = ",,,unlock";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum GameModeSequence {
    Lock,
    Unlock,
}

pub(in crate::platform::windows) struct GameModeCommandRecognizer {
    suffix: String,
    foreground: Option<HWND>,
    lock_focus: Option<FocusTarget>,
    sequence: Option<GameModeSequence>,
    keys_down: [bool; 256],
}

impl Default for GameModeCommandRecognizer {
    fn default() -> Self {
        Self {
            suffix: String::new(),
            foreground: None,
            lock_focus: None,
            sequence: None,
            keys_down: [false; 256],
        }
    }
}

impl GameModeCommandRecognizer {
    pub(in crate::platform::windows) fn begin_lock_suffix(
        &mut self,
        foreground: HWND,
        focus: Option<FocusTarget>,
        trigger: Key,
        trigger_virtual_key: u16,
    ) -> bool {
        let Key::Character(character) = trigger else {
            self.reset();
            return false;
        };
        let Some(focus) = focus else {
            self.reset();
            return false;
        };
        if foreground == 0
            || focus.foreground != foreground
            || !character.eq_ignore_ascii_case(&'l')
        {
            self.reset();
            return false;
        }

        self.reset();
        self.suffix.push_str(",,,l");
        self.foreground = Some(foreground);
        self.lock_focus = Some(focus);
        self.sequence = Some(GameModeSequence::Lock);
        self.mark_key_down(trigger_virtual_key);
        true
    }

    pub(in crate::platform::windows) fn is_lock_pending(&self) -> bool {
        self.sequence == Some(GameModeSequence::Lock)
    }

    pub(in crate::platform::windows) fn observe_lock_suffix_keydown(
        &mut self,
        foreground: HWND,
        focus: Option<FocusTarget>,
        virtual_key: u16,
        key: Key,
        engine_updated: bool,
    ) -> bool {
        if !self.is_lock_pending() {
            return false;
        }
        if !self.keep_lock_focus(foreground, focus) {
            return false;
        }
        if !self.mark_key_down(virtual_key) {
            return false;
        }
        if !engine_updated {
            self.reset();
            return false;
        }

        self.append_key_and_match(key, GAME_MODE_LOCK_SEQUENCE)
    }

    pub(in crate::platform::windows) fn observe_unlock_keydown(
        &mut self,
        foreground: HWND,
        virtual_key: u16,
        key: Key,
        shortcut_modifiers_clear: bool,
    ) -> bool {
        if foreground == 0 || !shortcut_modifiers_clear {
            self.reset();
            return false;
        }
        if self.sequence == Some(GameModeSequence::Unlock)
            && self
                .foreground
                .is_some_and(|previous| previous != foreground)
        {
            self.reset();
            return false;
        }
        if self.sequence != Some(GameModeSequence::Unlock) {
            self.reset();
            self.foreground = Some(foreground);
            self.sequence = Some(GameModeSequence::Unlock);
        }
        if !self.mark_key_down(virtual_key) {
            return false;
        }

        self.append_key_and_match(key, GAME_MODE_UNLOCK_SUFFIX)
    }

    pub(in crate::platform::windows) fn release_key(&mut self, virtual_key: u16) {
        if let Some(is_down) = self.keys_down.get_mut(virtual_key as usize) {
            *is_down = false;
        }
    }

    fn mark_key_down(&mut self, virtual_key: u16) -> bool {
        let Some(is_down) = self.keys_down.get_mut(virtual_key as usize) else {
            return false;
        };
        if *is_down {
            false
        } else {
            *is_down = true;
            true
        }
    }

    fn keep_lock_focus(&mut self, foreground: HWND, focus: Option<FocusTarget>) -> bool {
        if foreground == 0 || self.foreground != Some(foreground) || self.lock_focus != focus {
            self.reset();
            false
        } else {
            true
        }
    }

    fn append_key_and_match(&mut self, key: Key, expected: &str) -> bool {
        let Key::Character(character) = key else {
            self.reset();
            return false;
        };
        if !(character.is_ascii_alphabetic() || character == ',') {
            self.reset();
            return false;
        }

        self.suffix.push(character.to_ascii_lowercase());
        let excess = self.suffix.len().saturating_sub(expected.len());
        if excess > 0 {
            self.suffix.drain(..excess);
        }
        if self.suffix.ends_with(expected) {
            self.reset();
            true
        } else {
            false
        }
    }

    pub(in crate::platform::windows) fn reset(&mut self) {
        self.suffix.clear();
        self.foreground = None;
        self.lock_focus = None;
        self.sequence = None;
        self.keys_down.fill(false);
    }
}

pub(in crate::platform::windows) fn mode_switch_allowed(
    engine_enabled: bool,
    game_mode: bool,
) -> bool {
    engine_enabled && !game_mode
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
