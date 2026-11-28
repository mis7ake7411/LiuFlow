use super::*;
use std::cell::Cell;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_ADD, VK_BACK, VK_CAPITAL, VK_CONTROL, VK_DECIMAL, VK_DIVIDE, VK_F1, VK_LCONTROL, VK_LSHIFT,
    VK_LWIN, VK_MULTIPLY, VK_NUMPAD0, VK_OEM_1, VK_OEM_8, VK_OEM_102, VK_RETURN, VK_RSHIFT,
    VK_SHIFT, VK_SPACE,
};

#[test]
fn printable_key_filter_accepts_only_ascii_input_key_ranges() {
    for virtual_key in [
        b'A' as u32,
        b'Z' as u32,
        b'0' as u32,
        b'9' as u32,
        VK_NUMPAD0 as u32,
        VK_MULTIPLY as u32,
        VK_ADD as u32,
        VK_DIVIDE as u32,
        VK_DECIMAL as u32,
        VK_SPACE as u32,
        VK_OEM_1 as u32,
        VK_OEM_8 as u32,
        VK_OEM_102 as u32,
    ] {
        assert!(
            is_supported_printable_key(virtual_key),
            "expected VK {virtual_key:#x} to be eligible"
        );
    }

    for virtual_key in [
        0,
        b'@' as u32,
        VK_BACK as u32,
        VK_RETURN as u32,
        VK_F1 as u32,
        VK_CAPITAL as u32,
        VK_CONTROL as u32,
        VK_LCONTROL as u32,
        VK_LSHIFT as u32,
        VK_RSHIFT as u32,
        VK_LWIN as u32,
    ] {
        assert!(
            !is_supported_printable_key(virtual_key),
            "expected VK {virtual_key:#x} to be rejected"
        );
    }
}

#[test]
fn keyboard_state_uses_tracked_modifiers_current_key_and_caps_toggle() {
    let mut pressed = [false; 256];
    pressed[VK_LSHIFT as usize] = true;
    pressed[VK_LCONTROL as usize] = true;
    pressed[VK_LWIN as usize] = true;
    pressed[b'B' as usize] = true;

    let state = build_keyboard_state(b'A' as u32, &pressed, true);

    assert_eq!(state[VK_SHIFT as usize], 0x80);
    assert_eq!(state[VK_LSHIFT as usize], 0x80);
    assert_eq!(state[VK_CONTROL as usize], 0x80);
    assert_eq!(state[VK_LCONTROL as usize], 0x80);
    assert_eq!(state[VK_LWIN as usize], 0x80);
    assert_eq!(state[b'A' as usize], 0x80);
    assert_eq!(state[VK_CAPITAL as usize], 0x01);
    assert_eq!(state[b'B' as usize], 0);

    let without_caps = build_keyboard_state(b'A' as u32, &pressed, false);
    assert_eq!(without_caps[VK_CAPITAL as usize], 0);

    let mut generic_shift_pressed = [false; 256];
    generic_shift_pressed[VK_SHIFT as usize] = true;
    let generic_shift_state = build_keyboard_state(b'A' as u32, &generic_shift_pressed, false);
    assert_eq!(generic_shift_state[VK_SHIFT as usize], 0x80);
}

#[test]
fn translation_decoder_accepts_one_printable_ascii_unit_only() {
    for (unit, expected) in [(0x20, ' '), (0x21, '!'), (0x7e, '~')] {
        let mut output = [0u16; TRANSLATION_BUFFER_LEN];
        output[0] = unit;
        assert_eq!(decode_translation(1, &output), Some(expected));
    }

    for unit in [0x00, 0x1f, 0x7f, 0x80, 0xd800, 0xffff] {
        let mut output = [0u16; TRANSLATION_BUFFER_LEN];
        output[0] = unit;
        assert_eq!(decode_translation(1, &output), None, "unit {unit:#x}");
    }

    let mut ascii = [0u16; TRANSLATION_BUFFER_LEN];
    ascii[0] = b'A' as u16;
    for count in [-2, -1, 0, 2, 8, 9] {
        assert_eq!(decode_translation(count, &ascii), None, "count {count}");
    }
}

#[test]
fn translation_seam_calls_converter_once_with_no_state_change_flag_and_eight_units() {
    let calls = Cell::new(0);
    let state = [0; 256];
    let result = translate_once(
        b'A' as u32,
        0x1e,
        &state,
        0,
        |virtual_key, scan_code, actual_state, output, buffer_len, flags, layout| {
            calls.set(calls.get() + 1);
            assert_eq!(virtual_key, b'A' as u32);
            assert_eq!(scan_code, 0x1e);
            assert_eq!(actual_state[0], 0);
            assert_eq!(buffer_len, TRANSLATION_BUFFER_LEN as i32);
            assert_eq!(flags, 4);
            assert_eq!(layout, 0);
            output[0] = b'A' as u16;
            1
        },
    );

    assert_eq!(result, Some('A'));
    assert_eq!(calls.get(), 1);
}

#[test]
fn event_gate_allows_shift_but_does_not_translate_shortcuts_keyup_or_invalid_keys() {
    let calls = Cell::new(0);
    let state = [0; 256];
    let invoke = || {
        translate_once(
            b'X' as u32,
            0x2d,
            &state,
            0,
            |_, _, _, output, buffer_len, flags, _| {
                calls.set(calls.get() + 1);
                assert_eq!(buffer_len, TRANSLATION_BUFFER_LEN as i32);
                assert_eq!(flags, 4);
                output[0] = b'x' as u16;
                1
            },
        )
    };

    assert_eq!(
        with_eligible_event(
            b'X' as u32,
            0,
            KeyModifiers {
                shift: true,
                ..KeyModifiers::default()
            },
            invoke,
        ),
        Some('x')
    );
    assert_eq!(calls.get(), 1);

    for (virtual_key, flags, modifiers) in [
        (b'X' as u32, KEYUP_FLAG, KeyModifiers::default()),
        (
            b'X' as u32,
            0,
            KeyModifiers {
                control: true,
                ..KeyModifiers::default()
            },
        ),
        (b'X' as u32, ALT_DOWN_FLAG, KeyModifiers::default()),
        (
            b'X' as u32,
            0,
            KeyModifiers {
                alt: true,
                ..KeyModifiers::default()
            },
        ),
        (
            b'X' as u32,
            0,
            KeyModifiers {
                windows: true,
                ..KeyModifiers::default()
            },
        ),
        (VK_F1 as u32, 0, KeyModifiers::default()),
    ] {
        assert_eq!(
            with_eligible_event(virtual_key, flags, modifiers, invoke),
            None
        );
    }
    assert_eq!(calls.get(), 1);
}
