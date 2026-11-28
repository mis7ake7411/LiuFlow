use super::keyboard::{KeyModifiers, key_modifiers};
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, GetKeyboardLayout, ToUnicodeEx, VK_CAPITAL, VK_CONTROL, VK_LCONTROL, VK_LMENU,
    VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::TextServices::HKL;
use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

const KEYUP_FLAG: u32 = 0x80;
const ALT_DOWN_FLAG: u32 = 0x20;
const TRANSLATION_FLAGS: u32 = 4;
const TRANSLATION_BUFFER_LEN: usize = 8;

/// Translates one printable key through the foreground window's keyboard layout.
///
/// `ToUnicodeEx` flag 4 prevents keyboard-state changes and is supported starting
/// with Windows 10 version 1607. Unsupported keys, modifiers, or translations
/// pass through unchanged.
pub(in crate::platform::windows) fn printable_ascii(
    virtual_key: u32,
    scan_code: u32,
    flags: u32,
    pressed: &[bool; 256],
    foreground: HWND,
) -> Option<char> {
    if !is_supported_printable_key(virtual_key) || flags & KEYUP_FLAG != 0 {
        return None;
    }

    let modifiers = key_modifiers(virtual_key, flags, pressed);
    with_eligible_event(virtual_key, flags, modifiers, || {
        // Resolve the layout for the focused target on every event. Treat missing
        // foreground context as unavailable instead of using this thread's layout.
        let foreground_thread = unsafe { GetWindowThreadProcessId(foreground, null_mut()) };
        if foreground_thread == 0 {
            return None;
        }
        let keyboard_layout = unsafe { GetKeyboardLayout(foreground_thread) };
        if keyboard_layout == 0 {
            return None;
        }

        let caps_lock_on = unsafe { GetKeyState(VK_CAPITAL as i32) } & 1 != 0;
        let keyboard_state = build_keyboard_state(virtual_key, pressed, caps_lock_on);
        translate_once(
            virtual_key,
            scan_code,
            &keyboard_state,
            keyboard_layout,
            |virtual_key, scan_code, keyboard_state, output, buffer_len, flags, layout| unsafe {
                ToUnicodeEx(
                    virtual_key,
                    scan_code,
                    keyboard_state.as_ptr(),
                    output.as_mut_ptr(),
                    buffer_len,
                    flags,
                    layout,
                )
            },
        )
    })
}

fn is_supported_printable_key(virtual_key: u32) -> bool {
    matches!(
        virtual_key,
        0x20 | 0x30..=0x39 | 0x41..=0x5a | 0x60..=0x6f | 0xba..=0xc0 | 0xdb..=0xdf | 0xe2
    )
}

fn build_keyboard_state(virtual_key: u32, pressed: &[bool; 256], caps_lock_on: bool) -> [u8; 256] {
    let mut state = [0; 256];

    for key in [
        VK_LCONTROL,
        VK_RCONTROL,
        VK_LMENU,
        VK_RMENU,
        VK_LSHIFT,
        VK_RSHIFT,
        VK_LWIN,
        VK_RWIN,
    ] {
        if pressed[key as usize] {
            state[key as usize] = 0x80;
        }
    }

    for (generic, left, right) in [
        (VK_CONTROL, VK_LCONTROL, VK_RCONTROL),
        (VK_MENU, VK_LMENU, VK_RMENU),
        (VK_SHIFT, VK_LSHIFT, VK_RSHIFT),
    ] {
        if pressed[generic as usize] || pressed[left as usize] || pressed[right as usize] {
            state[generic as usize] = 0x80;
        }
    }

    if let Some(current_key) = state.get_mut(virtual_key as usize) {
        *current_key |= 0x80;
    }
    state[VK_CAPITAL as usize] = u8::from(caps_lock_on);
    state
}

fn decode_translation(count: i32, output: &[u16; TRANSLATION_BUFFER_LEN]) -> Option<char> {
    if count != 1 || !(0x20..=0x7e).contains(&output[0]) {
        return None;
    }
    Some(output[0] as u8 as char)
}

fn with_eligible_event(
    virtual_key: u32,
    flags: u32,
    modifiers: KeyModifiers,
    translate: impl FnOnce() -> Option<char>,
) -> Option<char> {
    if !is_supported_printable_key(virtual_key)
        || flags & (KEYUP_FLAG | ALT_DOWN_FLAG) != 0
        || modifiers.control
        || modifiers.alt
        || modifiers.windows
    {
        return None;
    }
    translate()
}

fn translate_once(
    virtual_key: u32,
    scan_code: u32,
    keyboard_state: &[u8; 256],
    keyboard_layout: HKL,
    translate: impl FnOnce(
        u32,
        u32,
        &[u8; 256],
        &mut [u16; TRANSLATION_BUFFER_LEN],
        i32,
        u32,
        HKL,
    ) -> i32,
) -> Option<char> {
    let mut output = [0; TRANSLATION_BUFFER_LEN];
    let count = translate(
        virtual_key,
        scan_code,
        keyboard_state,
        &mut output,
        TRANSLATION_BUFFER_LEN as i32,
        TRANSLATION_FLAGS,
        keyboard_layout,
    );
    decode_translation(count, &output)
}

#[cfg(test)]
mod tests;
