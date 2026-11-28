use std::{
    mem::{size_of, zeroed},
    ptr::null,
};

use windows_sys::Win32::{
    Foundation::{GetLastError, LPARAM, LRESULT, WPARAM},
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentProcessId},
    UI::{
        Input::KeyboardAndMouse::{
            GetKeyState, VK_BACK, VK_CAPITAL, VK_CONTROL, VK_ESCAPE, VK_LCONTROL, VK_LMENU,
            VK_LSHIFT, VK_LWIN, VK_MENU, VK_OEM_PERIOD, VK_RCONTROL, VK_RETURN, VK_RMENU,
            VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_SPACE,
        },
        WindowsAndMessaging::{
            CallNextHookEx, GUITHREADINFO, GWL_STYLE, GetClassNameW, GetForegroundWindow,
            GetGUIThreadInfo, GetWindowLongW, GetWindowThreadProcessId, HHOOK, KBDLLHOOKSTRUCT,
            PostMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_KEYDOWN,
            WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
        },
    },
};

use liuflow::core::engine::{Action, Key};

use super::{
    runtime::{FocusTarget, RUNTIME, WM_REFRESH, WM_SUBMIT},
    send_text::INJECTION_TAG,
};

pub(super) fn install() -> Result<HHOOK, u32> {
    let module = unsafe { GetModuleHandleW(null()) };
    let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), module, 0) };
    if hook == 0 {
        Err(unsafe { GetLastError() })
    } else {
        Ok(hook)
    }
}

pub(super) fn uninstall(hook: HHOOK) {
    if hook != 0 {
        unsafe { UnhookWindowsHookEx(hook) };
    }
}

unsafe extern "system" fn keyboard_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code < 0 || lparam == 0 {
        return unsafe { CallNextHookEx(0, code, wparam, lparam) };
    }
    let event = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
    if event.dwExtraInfo == INJECTION_TAG {
        return unsafe { CallNextHookEx(0, code, wparam, lparam) };
    }

    let key_message = wparam as u32;
    let is_down = matches!(key_message, WM_KEYDOWN | WM_SYSKEYDOWN);
    let is_up = matches!(key_message, WM_KEYUP | WM_SYSKEYUP);
    if !is_down && !is_up {
        return unsafe { CallNextHookEx(0, code, wparam, lparam) };
    }

    let vk = event.vkCode as usize;
    if vk >= 256 {
        return unsafe { CallNextHookEx(0, code, wparam, lparam) };
    }
    if is_modifier_key(event.vkCode) {
        RUNTIME.with(|state| {
            if let Some(runtime) = state.borrow_mut().as_mut() {
                runtime.modifier_keys_down[vk] = is_down;
            }
        });
        return unsafe { CallNextHookEx(0, code, wparam, lparam) };
    }

    if is_up {
        let swallowed = RUNTIME.with(|state| {
            let mut binding = state.borrow_mut();
            let Some(runtime) = binding.as_mut() else {
                return false;
            };
            let swallowed = runtime.swallowed_keys[vk];
            runtime.swallowed_keys[vk] = false;
            swallowed
        });
        if swallowed {
            return 1;
        }
        return unsafe { CallNextHookEx(0, code, wparam, lparam) };
    }

    let mut result = 0isize;
    RUNTIME.with(|state| {
        let mut state = state.borrow_mut();
        let Some(runtime) = state.as_mut() else {
            return;
        };
        if !runtime.engine.enabled() {
            return;
        }

        let was_swallowed = runtime.swallowed_keys[vk];
        let key = map_key(event.vkCode, event.flags, &runtime.modifier_keys_down);
        let composing = runtime.engine.code().is_some();
        if composing {
            let current = current_focus_target();
            if current != runtime.target {
                runtime.engine.set_enabled(true);
                runtime.target = None;
                runtime.status = "組字已取消：前景視窗或焦點已變更。".to_owned();
                unsafe { PostMessageW(runtime.main_window, WM_REFRESH, 0, 0) };
                result = if was_swallowed { 1 } else { 0 };
                return;
            }
        } else if matches!(key, Key::Character(_)) {
            let Some(target) = current_focus_target() else {
                return;
            };
            runtime.target = Some(target);
        } else {
            return;
        }

        if was_swallowed && !matches!(key, Key::Character(_) | Key::Backspace) {
            result = 1;
            return;
        }

        let action = runtime.engine.process(key);
        match action {
            Action::PassThrough => {
                if was_swallowed {
                    result = 1;
                }
            }
            Action::Updated => {
                runtime.swallowed_keys[vk] = true;
                result = 1;
            }
            Action::Cancelled => {
                runtime.swallowed_keys[vk] = true;
                runtime.target = None;
                result = 1;
            }
            Action::CancelledPassThrough => {
                runtime.target = None;
                result = if was_swallowed { 1 } else { 0 };
            }
            Action::Commit(text) => {
                runtime.swallowed_keys[vk] = true;
                let target = runtime.target.take();
                match target {
                    Some(target) if current_focus_target() == Some(target) => {
                        if runtime.pending_commit.is_some() {
                            runtime.status = "送字佇列忙碌；本次已取消且未重送。".to_owned();
                        } else {
                            runtime.pending_commit = Some((target, text));
                            let posted =
                                unsafe { PostMessageW(runtime.main_window, WM_SUBMIT, 0, 0) };
                            if posted == 0 {
                                let error = unsafe { GetLastError() };
                                runtime.pending_commit = None;
                                runtime.status = format!(
                                    "無法排入送字作業（Windows 錯誤碼 {error}）；已取消且未重送。"
                                );
                            } else {
                                runtime.status = "送字已排程。".to_owned();
                            }
                        }
                    }
                    _ => {
                        runtime.status = "送字前焦點已變更，已取消且未重送。".to_owned();
                    }
                }
                result = 1;
            }
        }
        unsafe { PostMessageW(runtime.main_window, WM_REFRESH, 0, 0) };
    });

    if result == 0 {
        unsafe { CallNextHookEx(0, code, wparam, lparam) }
    } else {
        result
    }
}

pub(super) fn current_focus_target() -> Option<FocusTarget> {
    unsafe {
        let foreground = GetForegroundWindow();
        if foreground == 0 {
            return None;
        }
        let mut process_id = 0u32;
        let thread_id = GetWindowThreadProcessId(foreground, &mut process_id);
        if thread_id == 0 || process_id == GetCurrentProcessId() {
            return None;
        }

        let mut information: GUITHREADINFO = zeroed();
        information.cbSize = size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(thread_id, &mut information) == 0 || information.hwndFocus == 0 {
            return None;
        }
        if !is_supported_edit_control(information.hwndFocus) {
            return None;
        }

        let mut focused_process_id = 0u32;
        GetWindowThreadProcessId(information.hwndFocus, &mut focused_process_id);
        if focused_process_id != process_id || focused_process_id == GetCurrentProcessId() {
            return None;
        }

        Some(FocusTarget {
            foreground,
            focus: information.hwndFocus,
            process_id,
        })
    }
}

unsafe fn is_supported_edit_control(window: isize) -> bool {
    let mut class_name = [0u16; 64];
    let count = unsafe { GetClassNameW(window, class_name.as_mut_ptr(), class_name.len() as i32) };
    if count <= 0 {
        return false;
    }
    let class_name = String::from_utf16_lossy(&class_name[..count as usize]);
    let supported = matches!(
        class_name.as_str(),
        "Edit" | "RichEdit20W" | "RICHEDIT50W" | "RichEditD2DPT"
    );
    if !supported {
        return false;
    }
    let style = unsafe { GetWindowLongW(window, GWL_STYLE) } as u32;
    is_supported_edit_style(style)
}

fn is_supported_edit_style(style: u32) -> bool {
    style != 0 && style & (0x20 | 0x0800) == 0
}

#[derive(Clone, Copy, Debug, Default)]
struct KeyModifiers {
    control: bool,
    alt: bool,
    shift: bool,
    windows: bool,
    caps_lock: bool,
}

pub(super) fn current_modifier_keys() -> [bool; 256] {
    let mut pressed = [false; 256];
    for key in [
        VK_CONTROL,
        VK_LCONTROL,
        VK_RCONTROL,
        VK_MENU,
        VK_LMENU,
        VK_RMENU,
        VK_SHIFT,
        VK_LSHIFT,
        VK_RSHIFT,
        VK_LWIN,
        VK_RWIN,
    ] {
        pressed[key as usize] = key_down(key);
    }
    pressed
}

fn map_key(virtual_key: u32, flags: u32, pressed: &[bool; 256]) -> Key {
    let is_letter = (b'A' as u32..=b'Z' as u32).contains(&virtual_key);
    let modifiers = KeyModifiers {
        control: any_key_down(&[VK_CONTROL, VK_LCONTROL, VK_RCONTROL], pressed),
        alt: flags & 0x20 != 0 || any_key_down(&[VK_MENU, VK_LMENU, VK_RMENU], pressed),
        shift: any_key_down(&[VK_SHIFT, VK_LSHIFT, VK_RSHIFT], pressed),
        windows: any_key_down(&[VK_LWIN, VK_RWIN], pressed),
        caps_lock: is_letter && unsafe { GetKeyState(VK_CAPITAL as i32) } & 1 != 0,
    };
    map_key_with_modifiers(virtual_key, modifiers)
}

fn any_key_down(keys: &[u16], pressed: &[bool; 256]) -> bool {
    keys.iter().any(|key| pressed[*key as usize])
}

fn map_key_with_modifiers(virtual_key: u32, modifiers: KeyModifiers) -> Key {
    let is_letter = (b'A' as u32..=b'Z' as u32).contains(&virtual_key);
    let control_shortcut = modifiers.control || modifiers.alt || modifiers.windows;
    if is_letter {
        if control_shortcut {
            return Key::Other;
        }
        let uppercase = modifiers.shift ^ modifiers.caps_lock;
        let letter = if uppercase {
            virtual_key as u8 as char
        } else {
            (virtual_key as u8 as char).to_ascii_lowercase()
        };
        return Key::Character(letter);
    }

    if virtual_key as u16 == VK_OEM_PERIOD {
        return if control_shortcut || modifiers.shift {
            Key::Other
        } else {
            Key::Character('.')
        };
    }

    let modified_control_key = control_shortcut || modifiers.shift;
    match virtual_key as u16 {
        VK_BACK if !modified_control_key => Key::Backspace,
        VK_SPACE if !modified_control_key => Key::Space,
        VK_RETURN if !modified_control_key => Key::Enter,
        VK_ESCAPE if !modified_control_key => Key::Escape,
        _ => Key::Other,
    }
}

fn key_down(virtual_key: u16) -> bool {
    (unsafe { GetKeyState(virtual_key as i32) }) < 0
}

fn is_modifier_key(virtual_key: u32) -> bool {
    matches!(
        virtual_key as u16,
        VK_CONTROL
            | VK_LCONTROL
            | VK_RCONTROL
            | VK_MENU
            | VK_LMENU
            | VK_RMENU
            | VK_SHIFT
            | VK_LSHIFT
            | VK_RSHIFT
            | VK_LWIN
            | VK_RWIN
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_period_key_when_unmodified() {
        assert_eq!(
            map_key_with_modifiers(VK_OEM_PERIOD as u32, KeyModifiers::default()),
            Key::Character('.')
        );
    }

    #[test]
    fn leaves_shifted_or_alt_period_key_unmodified() {
        assert_eq!(
            map_key_with_modifiers(
                VK_OEM_PERIOD as u32,
                KeyModifiers {
                    shift: true,
                    ..KeyModifiers::default()
                }
            ),
            Key::Other
        );
        assert_eq!(
            map_key_with_modifiers(
                VK_OEM_PERIOD as u32,
                KeyModifiers {
                    alt: true,
                    ..KeyModifiers::default()
                }
            ),
            Key::Other
        );
        assert_eq!(
            map_key_with_modifiers(
                VK_OEM_PERIOD as u32,
                KeyModifiers {
                    control: true,
                    ..KeyModifiers::default()
                }
            ),
            Key::Other
        );
    }

    #[test]
    fn win_modified_letters_are_not_input_codes() {
        assert_eq!(
            map_key_with_modifiers(
                b'E' as u32,
                KeyModifiers {
                    windows: true,
                    ..KeyModifiers::default()
                }
            ),
            Key::Other
        );
    }

    #[test]
    fn ctrl_or_shift_modified_space_is_not_a_commit_key() {
        assert_eq!(
            map_key_with_modifiers(
                VK_SPACE as u32,
                KeyModifiers {
                    control: true,
                    ..KeyModifiers::default()
                }
            ),
            Key::Other
        );
        assert_eq!(
            map_key_with_modifiers(
                VK_SPACE as u32,
                KeyModifiers {
                    shift: true,
                    ..KeyModifiers::default()
                }
            ),
            Key::Other
        );
    }

    #[test]
    fn shift_enter_is_not_a_raw_code_commit_key() {
        assert_eq!(
            map_key_with_modifiers(
                VK_RETURN as u32,
                KeyModifiers {
                    shift: true,
                    ..KeyModifiers::default()
                }
            ),
            Key::Other
        );
    }

    #[test]
    fn preserves_unmodified_control_keys_and_shifted_letter_codes() {
        assert_eq!(
            map_key_with_modifiers(VK_SPACE as u32, KeyModifiers::default()),
            Key::Space
        );
        assert_eq!(
            map_key_with_modifiers(VK_RETURN as u32, KeyModifiers::default()),
            Key::Enter
        );
        assert_eq!(
            map_key_with_modifiers(
                b'A' as u32,
                KeyModifiers {
                    shift: true,
                    ..KeyModifiers::default()
                }
            ),
            Key::Character('A')
        );
    }

    #[test]
    fn rejects_zero_password_and_read_only_edit_styles() {
        assert!(!is_supported_edit_style(0));
        assert!(!is_supported_edit_style(0x20));
        assert!(!is_supported_edit_style(0x0800));
        assert!(is_supported_edit_style(0x4000_0000));
    }
}
