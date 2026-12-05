use std::cell::Cell;

use windows_sys::Win32::{
    Foundation::HWND,
    UI::Input::KeyboardAndMouse::{VK_LSHIFT, VK_OEM_COMMA},
};

use super::*;
use crate::platform::windows::{input::focus::FocusTarget, input::keyboard::KeyboardEventOrigin};

#[test]
fn reentrant_self_injected_reset_is_deferred_until_runtime_borrow_is_released() {
    use std::cell::{Cell, RefCell};

    let pending = Cell::new(false);
    let state = RefCell::new(false);
    let active_runtime_borrow = state.borrow_mut();

    let reset_now = super::reset_game_mode_state(&pending, &state, |was_reset| *was_reset = true);

    assert!(
        !reset_now,
        "a reentrant hook must not panic or borrow Runtime"
    );
    assert!(pending.get(), "the reset must remain pending");
    drop(active_runtime_borrow);

    assert!(super::apply_pending_game_mode_reset(
        &pending,
        &state,
        |was_reset| {
            *was_reset = true;
        }
    ));
    assert!(!pending.get());
    assert!(*state.borrow());
}

#[test]
fn unloading_clears_a_deferred_runtime_game_mode_reset() {
    use super::super::super::runtime::RUNTIME;

    let mut runtime = runtime();
    assert!(runtime.game_mode_commands.begin_lock_suffix(
        1,
        editable_focus(),
        Key::Character('l'),
        b'L' as u16,
    ));
    RUNTIME.with(|state| *state.borrow_mut() = Some(runtime));

    RUNTIME.with(|state| {
        let active_runtime_borrow = state.borrow_mut();
        super::reset_runtime_game_mode_commands_if_available();
        assert!(
            super::PENDING_GAME_MODE_RESET.with(|pending| pending.get()),
            "a reentrant reset must remain pending"
        );
        drop(active_runtime_borrow);
    });

    super::clear_pending_reset();
    assert!(!super::PENDING_GAME_MODE_RESET.with(|pending| pending.get()));
    super::apply_deferred_runtime_game_mode_reset();

    RUNTIME.with(|state| {
        let state = state.borrow();
        assert!(
            state
                .as_ref()
                .expect("test runtime remains installed")
                .game_mode_commands
                .is_lock_pending(),
            "unloading discards a pending game-mode reset"
        );
    });
    RUNTIME.with(|state| {
        state.borrow_mut().take();
    });
}

fn runtime() -> Runtime {
    super::super::super::runtime::test_runtime()
}

fn editable_focus() -> Option<FocusTarget> {
    Some(FocusTarget::win32(1, 2, 3))
}

fn sample_foreground(reads: &Cell<usize>) -> impl FnOnce() -> HWND + '_ {
    move || {
        reads.set(reads.get() + 1);
        1
    }
}

fn physical_key_event(
    runtime: &mut Runtime,
    is_up: bool,
    virtual_key: u32,
    reads: &Cell<usize>,
) -> LockedKeyRoute {
    route_locked_key(
        runtime,
        is_up,
        KeyboardEventOrigin::Physical,
        virtual_key,
        0,
        sample_foreground(reads),
    )
}

#[test]
fn release_clears_swallow_state_command_repeat_and_recognizer_key() {
    let mut runtime = runtime();
    let reads = Cell::new(0);
    let comma = VK_OEM_COMMA as u32;

    assert_eq!(
        physical_key_event(&mut runtime, false, comma, &reads),
        LockedKeyRoute::PassThrough
    );
    runtime.swallowed_keys[comma as usize] = true;
    runtime.command_key_repeat.begin(comma as usize);

    assert_eq!(
        physical_key_event(&mut runtime, true, comma, &reads),
        LockedKeyRoute::ConsumeRelease
    );
    assert!(!runtime.swallowed_keys[comma as usize]);
    assert!(!runtime.command_key_repeat.swallows_keydown(comma as usize));

    let rest = ",,unlock";
    for (index, character) in rest.chars().enumerate() {
        let virtual_key = if character == ',' {
            comma
        } else {
            character.to_ascii_uppercase() as u32
        };
        let route = physical_key_event(&mut runtime, false, virtual_key, &reads);
        assert_eq!(
            route,
            if index + 1 == rest.len() {
                LockedKeyRoute::RequestUnlock
            } else {
                LockedKeyRoute::PassThrough
            },
            "suffix at {character}"
        );
        if route != LockedKeyRoute::RequestUnlock {
            assert_eq!(
                physical_key_event(&mut runtime, true, virtual_key, &reads),
                LockedKeyRoute::PassThrough
            );
        }
    }
    assert_eq!(reads.get(), 1 + rest.len());
}

#[test]
fn locked_down_and_repeat_always_pass_while_release_uses_saved_swallow_state() {
    let virtual_key = b'X' as u32;
    for (swallowed, command_repeat, consume_release) in [
        (false, false, false),
        (true, false, true),
        (false, true, true),
        (true, true, true),
    ] {
        let mut runtime = runtime();
        let reads = Cell::new(0);
        runtime.swallowed_keys[virtual_key as usize] = swallowed;
        if command_repeat {
            runtime.command_key_repeat.begin(virtual_key as usize);
        }

        for _ in 0..2 {
            assert_eq!(
                physical_key_event(&mut runtime, false, virtual_key, &reads),
                LockedKeyRoute::PassThrough
            );
        }

        let expected_release = if consume_release {
            LockedKeyRoute::ConsumeRelease
        } else {
            LockedKeyRoute::PassThrough
        };
        assert_eq!(
            physical_key_event(&mut runtime, true, virtual_key, &reads),
            expected_release,
            "swallowed={swallowed}, command_repeat={command_repeat}"
        );
        assert!(!runtime.swallowed_keys[virtual_key as usize]);
        assert!(
            !runtime
                .command_key_repeat
                .swallows_keydown(virtual_key as usize)
        );

        assert_eq!(
            physical_key_event(&mut runtime, true, virtual_key, &reads),
            LockedKeyRoute::PassThrough,
            "second release must pass through"
        );
    }
}

#[test]
fn unlock_route_maps_punctuation_allows_shift_and_requests_unlock_without_swallowing_down() {
    let mut runtime = runtime();
    let reads = Cell::new(0);
    let comma = VK_OEM_COMMA as u32;

    for _ in 0..3 {
        assert_eq!(
            physical_key_event(&mut runtime, false, comma, &reads),
            LockedKeyRoute::PassThrough
        );
        physical_key_event(&mut runtime, true, comma, &reads);
    }

    let suffix = "unlock";
    for (index, character) in suffix.chars().enumerate() {
        if character == 'k' {
            runtime.modifier_keys_down[VK_LSHIFT as usize] = true;
        }
        let route = physical_key_event(
            &mut runtime,
            false,
            character.to_ascii_uppercase() as u32,
            &reads,
        );
        runtime.modifier_keys_down[VK_LSHIFT as usize] = false;
        assert_eq!(
            route,
            if index + 1 == suffix.len() {
                LockedKeyRoute::RequestUnlock
            } else {
                LockedKeyRoute::PassThrough
            },
            "suffix at {character}"
        );
        if route != LockedKeyRoute::RequestUnlock {
            physical_key_event(
                &mut runtime,
                true,
                character.to_ascii_uppercase() as u32,
                &reads,
            );
        }
    }
    assert_eq!(reads.get(), 3 + suffix.len());
}

#[test]
fn physical_long_window_alias_seeds_lock_and_only_updated_suffix_keys_advance_it() {
    let mut runtime = runtime();
    runtime.engine.set_enabled(true);
    let focus = editable_focus();
    let reads = Cell::new(0);

    begin_lock_after_command(
        &mut runtime,
        Command::LongWindow,
        KeyboardEventOrigin::Physical,
        focus,
        Key::Character('l'),
        b'L' as u32,
        sample_foreground(&reads),
    );
    assert!(runtime.game_mode_commands.is_lock_pending());
    assert_eq!(reads.get(), 1);
    release_key(&mut runtime, b'L' as u32);

    for (index, character) in "ock".chars().enumerate() {
        let virtual_key = character.to_ascii_uppercase() as u32;
        let matched = observe_lock_suffix_keydown(
            &mut runtime,
            KeyboardEventOrigin::Physical,
            virtual_key,
            Key::Character(character),
            focus,
            sample_foreground(&reads),
        );
        assert_eq!(matched, index + 1 == 3, "suffix at {character}");
        release_key(&mut runtime, virtual_key);
    }

    assert!(!runtime.game_mode_commands.is_lock_pending());
    assert_eq!(reads.get(), 1 + "ock".len());
}

#[test]
fn lock_begin_is_limited_to_physical_long_window_and_suffix_focus_must_match() {
    let mut runtime = runtime();
    runtime.engine.set_enabled(true);
    let focus = editable_focus();
    let reads = Cell::new(0);

    begin_lock_after_command(
        &mut runtime,
        Command::ShortWindow,
        KeyboardEventOrigin::Physical,
        focus,
        Key::Character('s'),
        b'S' as u32,
        sample_foreground(&reads),
    );
    begin_lock_after_command(
        &mut runtime,
        Command::LongWindow,
        KeyboardEventOrigin::ForeignInjected,
        focus,
        Key::Character('l'),
        b'L' as u32,
        sample_foreground(&reads),
    );
    assert_eq!(reads.get(), 0);
    assert!(!runtime.game_mode_commands.is_lock_pending());

    begin_lock_after_command(
        &mut runtime,
        Command::LongWindow,
        KeyboardEventOrigin::Physical,
        focus,
        Key::Character('l'),
        b'L' as u32,
        sample_foreground(&reads),
    );
    release_key(&mut runtime, b'L' as u32);
    let changed_focus = Some(FocusTarget::win32(1, 4, 3));

    assert!(!observe_lock_suffix_keydown(
        &mut runtime,
        KeyboardEventOrigin::Physical,
        b'O' as u32,
        Key::Character('o'),
        changed_focus,
        sample_foreground(&reads),
    ));
    assert_eq!(reads.get(), 2);
    assert!(!runtime.game_mode_commands.is_lock_pending());

    runtime
        .game_mode_commands
        .begin_lock_suffix(1, focus, Key::Character('l'), b'L' as u16);
    runtime.engine.set_enabled(false);
    assert!(!observe_lock_suffix_keydown(
        &mut runtime,
        KeyboardEventOrigin::Physical,
        b'O' as u32,
        Key::Character('o'),
        focus,
        sample_foreground(&reads),
    ));
    assert_eq!(reads.get(), 2);
    assert!(!runtime.game_mode_commands.is_lock_pending());
}
