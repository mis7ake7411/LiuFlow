use std::cell::{Cell, RefCell};

use windows_sys::Win32::Foundation::HWND;

use super::super::{
    input::{
        focus::FocusTarget,
        keyboard::{KeyboardEventOrigin, key_modifiers, map_key},
    },
    runtime::Runtime,
};
use liuflow::core::engine::{Command, Key, Mode};

thread_local! {
    static PENDING_GAME_MODE_RESET: Cell<bool> = const { Cell::new(false) };
}

fn reset_game_mode_state<T>(
    pending: &Cell<bool>,
    state: &RefCell<T>,
    reset: impl FnOnce(&mut T),
) -> bool {
    match state.try_borrow_mut() {
        Ok(mut state) => {
            reset(&mut state);
            pending.set(false);
            true
        }
        Err(_) => {
            pending.set(true);
            false
        }
    }
}

fn apply_pending_game_mode_reset<T>(
    pending: &Cell<bool>,
    state: &RefCell<T>,
    reset: impl FnOnce(&mut T),
) -> bool {
    pending.get() && reset_game_mode_state(pending, state, reset)
}

pub(super) fn reset_runtime_game_mode_commands_if_available() {
    PENDING_GAME_MODE_RESET.with(|pending| {
        super::super::runtime::RUNTIME.with(|state| {
            reset_game_mode_state(pending, state, |binding| {
                if let Some(runtime) = binding.as_mut() {
                    runtime.game_mode_commands.reset();
                }
            });
        });
    });
}

pub(super) fn apply_deferred_runtime_game_mode_reset() {
    PENDING_GAME_MODE_RESET.with(|pending| {
        if !pending.get() {
            return;
        }
        super::super::runtime::RUNTIME.with(|state| {
            apply_pending_game_mode_reset(pending, state, |binding| {
                if let Some(runtime) = binding.as_mut() {
                    runtime.game_mode_commands.reset();
                }
            });
        });
    });
}

pub(super) fn clear_pending_reset() {
    PENDING_GAME_MODE_RESET.with(|pending| pending.set(false));
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum LockedKeyRoute {
    PassThrough,
    ConsumeRelease,
    RequestUnlock,
}

pub(super) fn route_locked_key(
    runtime: &mut Runtime,
    is_up: bool,
    origin: KeyboardEventOrigin,
    virtual_key: u32,
    event_flags: u32,
    foreground: impl FnOnce() -> HWND,
) -> LockedKeyRoute {
    if is_up {
        return if release_key(runtime, virtual_key) {
            LockedKeyRoute::ConsumeRelease
        } else {
            LockedKeyRoute::PassThrough
        };
    }

    let key = map_key(virtual_key, event_flags, &runtime.modifier_keys_down);
    let modifiers = key_modifiers(virtual_key, event_flags, &runtime.modifier_keys_down);
    let shortcut_modifiers_clear = !modifiers.control && !modifiers.alt && !modifiers.windows;
    let foreground = foreground();
    let unlock_matched = origin.can_feed_game_mode_recognizer()
        && runtime.game_mode_commands.observe_unlock_keydown(
            foreground,
            virtual_key as u16,
            key,
            shortcut_modifiers_clear,
        );
    if unlock_matched {
        LockedKeyRoute::RequestUnlock
    } else {
        LockedKeyRoute::PassThrough
    }
}

pub(super) fn release_key(runtime: &mut Runtime, virtual_key: u32) -> bool {
    let vk = virtual_key as usize;
    runtime.game_mode_commands.release_key(virtual_key as u16);
    let swallowed_command_key = runtime.command_key_repeat.release(vk);
    let swallowed = runtime.swallowed_keys[vk] || swallowed_command_key;
    runtime.swallowed_keys[vk] = false;
    swallowed
}

pub(super) fn begin_lock_after_command(
    runtime: &mut Runtime,
    command: Command,
    origin: KeyboardEventOrigin,
    command_focus: Option<FocusTarget>,
    key: Key,
    virtual_key: u32,
    foreground: impl FnOnce() -> HWND,
) {
    if command == Command::LongWindow && origin.can_feed_game_mode_recognizer() {
        runtime.game_mode_commands.begin_lock_suffix(
            foreground(),
            command_focus,
            key,
            virtual_key as u16,
        );
    }
}

pub(super) fn observe_lock_suffix_keydown(
    runtime: &mut Runtime,
    origin: KeyboardEventOrigin,
    virtual_key: u32,
    key: Key,
    focus: Option<FocusTarget>,
    foreground: impl FnOnce() -> HWND,
) -> bool {
    if !origin.can_feed_game_mode_recognizer() || !runtime.game_mode_commands.is_lock_pending() {
        return false;
    }

    if runtime.engine.enabled() && runtime.engine.mode() == Mode::Chinese {
        runtime.game_mode_commands.observe_lock_suffix_keydown(
            foreground(),
            focus,
            virtual_key as u16,
            key,
            true,
        )
    } else {
        runtime.game_mode_commands.reset();
        false
    }
}

#[cfg(test)]
mod tests;
