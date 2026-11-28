use super::super::send_text::INJECTION_TAG;
use liuflow::core::engine::Key;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, VK_BACK, VK_CAPITAL, VK_CONTROL, VK_ESCAPE, VK_LCONTROL,
    VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_OEM_1, VK_OEM_2, VK_OEM_7, VK_OEM_COMMA,
    VK_OEM_MINUS, VK_OEM_PERIOD, VK_OEM_PLUS, VK_RCONTROL, VK_RETURN, VK_RMENU, VK_RSHIFT, VK_RWIN,
    VK_SHIFT, VK_SPACE,
};
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::platform::windows) enum CtrlSpaceAction {
    PassThrough,
    Consume,
    ToggleMode,
}

#[derive(Default)]
pub(in crate::platform::windows) struct CtrlSpaceKeyTracker {
    space_down: bool,
    swallowed_space: bool,
}

impl CtrlSpaceKeyTracker {
    pub(in crate::platform::windows) fn reset(&mut self) {
        self.space_down = false;
        self.swallowed_space = false;
    }

    pub(in crate::platform::windows) fn update(
        &mut self,
        is_down: bool,
        shortcut_enabled: bool,
        plain_ctrl_space: bool,
    ) -> CtrlSpaceAction {
        if is_down {
            if self.space_down {
                if self.swallowed_space {
                    CtrlSpaceAction::Consume
                } else {
                    CtrlSpaceAction::PassThrough
                }
            } else if shortcut_enabled && plain_ctrl_space {
                self.space_down = true;
                self.swallowed_space = true;
                CtrlSpaceAction::ToggleMode
            } else {
                self.space_down = true;
                CtrlSpaceAction::PassThrough
            }
        } else if self.space_down {
            self.space_down = false;
            if self.swallowed_space {
                self.swallowed_space = false;
                CtrlSpaceAction::Consume
            } else {
                CtrlSpaceAction::PassThrough
            }
        } else {
            CtrlSpaceAction::PassThrough
        }
    }
}

pub(in crate::platform::windows) fn is_plain_ctrl_space(modifiers: KeyModifiers) -> bool {
    modifiers.control && !modifiers.alt && !modifiers.windows && !modifiers.shift
}

fn is_injected_event(flags: u32) -> bool {
    flags & (0x10 | 0x02) != 0
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::platform::windows) enum KeyboardEventOrigin {
    Physical,
    ForeignInjected,
    LiuFlowInjected,
}

impl KeyboardEventOrigin {
    pub(in crate::platform::windows) fn bypasses_engine(self) -> bool {
        self == Self::LiuFlowInjected
    }

    pub(in crate::platform::windows) fn resets_game_mode_recognizer(self) -> bool {
        self != Self::Physical
    }

    pub(in crate::platform::windows) fn can_feed_game_mode_recognizer(self) -> bool {
        self == Self::Physical
    }
}

pub(in crate::platform::windows) fn keyboard_event_origin(
    extra_info: usize,
    flags: u32,
) -> KeyboardEventOrigin {
    if extra_info == INJECTION_TAG {
        KeyboardEventOrigin::LiuFlowInjected
    } else if is_injected_event(flags) {
        KeyboardEventOrigin::ForeignInjected
    } else {
        KeyboardEventOrigin::Physical
    }
}

pub(in crate::platform::windows) fn modifier_breaks_game_mode_command(virtual_key: u16) -> bool {
    !is_shift_key(virtual_key)
}

#[derive(Clone, Copy, Debug, Default)]
pub(in crate::platform::windows) struct KeyModifiers {
    pub(in crate::platform::windows) control: bool,
    pub(in crate::platform::windows) alt: bool,
    pub(in crate::platform::windows) shift: bool,
    pub(in crate::platform::windows) windows: bool,
    pub(in crate::platform::windows) caps_lock: bool,
}

pub(in crate::platform::windows) fn current_modifier_keys() -> [bool; 256] {
    let mut pressed = [false; 256];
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
        pressed[key as usize] = key_down(key);
    }
    pressed
}

pub(in crate::platform::windows) fn map_key(
    virtual_key: u32,
    flags: u32,
    pressed: &[bool; 256],
) -> Key {
    map_key_with_modifiers(virtual_key, key_modifiers(virtual_key, flags, pressed))
}

pub(in crate::platform::windows) fn key_modifiers(
    virtual_key: u32,
    flags: u32,
    pressed: &[bool; 256],
) -> KeyModifiers {
    let is_letter = (b'A' as u32..=b'Z' as u32).contains(&virtual_key);
    KeyModifiers {
        control: any_key_down(&[VK_CONTROL, VK_LCONTROL, VK_RCONTROL], pressed),
        alt: flags & 0x20 != 0 || any_key_down(&[VK_MENU, VK_LMENU, VK_RMENU], pressed),
        shift: any_key_down(&[VK_SHIFT, VK_LSHIFT, VK_RSHIFT], pressed),
        windows: any_key_down(&[VK_LWIN, VK_RWIN], pressed),
        caps_lock: is_letter && unsafe { GetKeyState(VK_CAPITAL as i32) } & 1 != 0,
    }
}

fn any_key_down(keys: &[u16], pressed: &[bool; 256]) -> bool {
    keys.iter().any(|key| pressed[*key as usize])
}

fn map_key_with_modifiers(virtual_key: u32, modifiers: KeyModifiers) -> Key {
    let is_letter = (b'A' as u32..=b'Z' as u32).contains(&virtual_key);
    let control_shortcut = modifiers.control || modifiers.alt || modifiers.windows;
    if control_shortcut {
        return Key::Shortcut;
    }

    if is_letter {
        let uppercase = modifiers.shift ^ modifiers.caps_lock;
        let letter = if uppercase {
            virtual_key as u8 as char
        } else {
            (virtual_key as u8 as char).to_ascii_lowercase()
        };
        return Key::Character(letter);
    }

    if (0x30..=0x39).contains(&virtual_key) || (0x60..=0x69).contains(&virtual_key) {
        return if modifiers.shift {
            Key::Other
        } else {
            let digit = if virtual_key <= 0x39 {
                virtual_key - 0x30
            } else {
                virtual_key - 0x60
            };
            Key::Digit(digit as u8)
        };
    }

    match virtual_key as u16 {
        VK_OEM_COMMA => return map_ascii_punctuation(',', modifiers),
        VK_OEM_PERIOD => return map_ascii_punctuation('.', modifiers),
        VK_OEM_2 => return map_ascii_punctuation('/', modifiers),
        VK_OEM_1 => return map_ascii_punctuation(';', modifiers),
        VK_OEM_7 => return map_ascii_punctuation('\'', modifiers),
        VK_OEM_PLUS => {
            return if modifiers.shift {
                Key::Character('+')
            } else {
                Key::Other
            };
        }
        VK_OEM_MINUS => {
            return if modifiers.shift {
                Key::Other
            } else {
                Key::Character('-')
            };
        }
        _ => {}
    }

    if virtual_key as u16 == VK_SPACE {
        return if modifiers.shift {
            Key::NextPage
        } else {
            Key::Space
        };
    }

    match virtual_key as u16 {
        VK_BACK if !modifiers.shift => Key::Backspace,
        VK_RETURN if modifiers.shift => Key::Shortcut,
        VK_RETURN => Key::Enter,
        VK_ESCAPE if !modifiers.shift => Key::Escape,
        _ => Key::Other,
    }
}

fn map_ascii_punctuation(character: char, modifiers: KeyModifiers) -> Key {
    if modifiers.shift {
        Key::Shortcut
    } else {
        Key::Character(character)
    }
}

#[derive(Clone, Copy, Debug)]
struct ShiftTap {
    started_at: u32,
    valid: bool,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::platform::windows) struct ShiftTapTracker {
    taps: [Option<ShiftTap>; 256],
}

impl Default for ShiftTapTracker {
    fn default() -> Self {
        Self { taps: [None; 256] }
    }
}

impl ShiftTapTracker {
    pub(in crate::platform::windows) fn reset(&mut self) {
        self.taps = [None; 256];
    }

    pub(in crate::platform::windows) fn update(
        &mut self,
        virtual_key: u16,
        is_down: bool,
        event_time: u32,
        pressed: &mut [bool; 256],
    ) -> bool {
        let key_index = virtual_key as usize;
        if is_shift_key(virtual_key) {
            if is_down {
                if !pressed[key_index] {
                    let another_shift_down = any_shift_down(pressed);
                    let valid = !another_shift_down && !any_shortcut_modifier_down(pressed);
                    if another_shift_down {
                        self.invalidate_pending();
                    }
                    self.taps[key_index] = Some(ShiftTap {
                        started_at: event_time,
                        valid,
                    });
                    pressed[key_index] = true;
                }
                false
            } else {
                let was_down = pressed[key_index];
                pressed[key_index] = false;
                self.taps[key_index]
                    .take()
                    .filter(|_| was_down)
                    .map(|tap| tap.valid && event_time.wrapping_sub(tap.started_at) < 500)
                    .unwrap_or(false)
            }
        } else {
            if is_down && any_shift_down(pressed) {
                self.invalidate_pending();
            }
            pressed[key_index] = is_down;
            false
        }
    }

    pub(in crate::platform::windows) fn invalidate_pending(&mut self) {
        for tap in self.taps.iter_mut().flatten() {
            tap.valid = false;
        }
    }
}

fn is_shift_key(virtual_key: u16) -> bool {
    matches!(virtual_key, VK_SHIFT | VK_LSHIFT | VK_RSHIFT)
}

fn any_shift_down(pressed: &[bool; 256]) -> bool {
    [VK_SHIFT, VK_LSHIFT, VK_RSHIFT]
        .iter()
        .any(|key| pressed[*key as usize])
}

fn any_shortcut_modifier_down(pressed: &[bool; 256]) -> bool {
    [
        VK_CONTROL,
        VK_LCONTROL,
        VK_RCONTROL,
        VK_MENU,
        VK_LMENU,
        VK_RMENU,
        VK_LWIN,
        VK_RWIN,
    ]
    .iter()
    .any(|key| pressed[*key as usize])
}

pub(in crate::platform::windows) fn normalize_virtual_key(virtual_key: u32, scan_code: u32) -> u32 {
    if virtual_key != VK_SHIFT as u32 {
        return virtual_key;
    }
    match scan_code {
        0x2a => VK_LSHIFT as u32,
        0x36 => VK_RSHIFT as u32,
        _ => virtual_key,
    }
}

pub(in crate::platform::windows) fn should_consume_swallowed_repeat(
    key: Key,
    was_swallowed: bool,
    composing: bool,
) -> bool {
    if !was_swallowed {
        return false;
    }
    match key {
        Key::Character(_) => false,
        Key::Backspace => !composing,
        _ => true,
    }
}

fn key_down(virtual_key: u16) -> bool {
    (unsafe { GetKeyState(virtual_key as i32) }) < 0
}

pub(in crate::platform::windows) fn is_modifier_key(virtual_key: u32) -> bool {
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

const MODIFIER_KEYS: [u16; 11] = [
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
];

const SIDE_MODIFIER_KEYS: [u16; 8] = [
    VK_LCONTROL,
    VK_RCONTROL,
    VK_LMENU,
    VK_RMENU,
    VK_LSHIFT,
    VK_RSHIFT,
    VK_LWIN,
    VK_RWIN,
];

pub(in crate::platform::windows) fn physical_modifier_snapshot(
    current_event: Option<u16>,
) -> [bool; 256] {
    let mut snapshot = [false; 256];
    for key in SIDE_MODIFIER_KEYS {
        if should_reconcile_modifier(key, current_event) {
            snapshot[key as usize] = (unsafe { GetAsyncKeyState(key as i32) }) < 0;
        }
    }

    for (generic, left, right) in [
        (VK_CONTROL, VK_LCONTROL, VK_RCONTROL),
        (VK_MENU, VK_LMENU, VK_RMENU),
        (VK_SHIFT, VK_LSHIFT, VK_RSHIFT),
    ] {
        if should_reconcile_modifier(generic, current_event) {
            snapshot[generic as usize] = snapshot[left as usize] || snapshot[right as usize];
        }
    }
    snapshot
}

pub(in crate::platform::windows) fn reconcile_modifier_state(
    tracker: &mut ShiftTapTracker,
    pressed: &mut [bool; 256],
    snapshot: &[bool; 256],
    current_event: Option<u16>,
) {
    let mut changed = false;
    for key in MODIFIER_KEYS {
        if !should_reconcile_modifier(key, current_event) {
            continue;
        }

        let index = key as usize;
        if pressed[index] != snapshot[index] {
            if is_shift_key(key) && pressed[index] && !snapshot[index] {
                tracker.taps[index] = None;
            }
            pressed[index] = snapshot[index];
            changed = true;
        }
    }
    if changed {
        tracker.invalidate_pending();
    }
}

fn should_reconcile_modifier(key: u16, current_event: Option<u16>) -> bool {
    let Some(current_event) = current_event else {
        return true;
    };
    !same_modifier_family(key, current_event)
}

fn same_modifier_family(first: u16, second: u16) -> bool {
    (is_shift_key(first) && is_shift_key(second))
        || (is_control_key(first) && is_control_key(second))
        || (is_alt_key(first) && is_alt_key(second))
        || first == second
}

fn is_control_key(key: u16) -> bool {
    matches!(key, VK_CONTROL | VK_LCONTROL | VK_RCONTROL)
}

fn is_alt_key(key: u16) -> bool {
    matches!(key, VK_MENU | VK_LMENU | VK_RMENU)
}

#[cfg(test)]
mod tests;
