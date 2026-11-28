use super::focus::FocusTarget;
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
#[path = "game_mode/tests.rs"]
mod tests;
