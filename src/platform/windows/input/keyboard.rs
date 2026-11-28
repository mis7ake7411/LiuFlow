use super::super::send_text::INJECTION_TAG;
use liuflow::core::engine::Key;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, VK_BACK, VK_CAPITAL, VK_CONTROL, VK_ESCAPE, VK_LCONTROL,
    VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_OEM_1, VK_OEM_7, VK_OEM_COMMA, VK_OEM_MINUS,
    VK_OEM_PERIOD, VK_OEM_PLUS, VK_RCONTROL, VK_RETURN, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
    VK_SPACE,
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
mod tests {
    use super::*;
    #[test]
    fn injected_keyboard_flags_are_detected() {
        assert!(!is_injected_event(0));
        assert!(is_injected_event(0x10));
        assert!(is_injected_event(0x02));
    }

    #[test]
    fn injected_event_routing_preserves_foreign_engine_input_but_excludes_game_mode_scanner() {
        let physical = keyboard_event_origin(0, 0);
        assert!(!physical.bypasses_engine());
        assert!(!physical.resets_game_mode_recognizer());
        assert!(physical.can_feed_game_mode_recognizer());

        let foreign_injected = keyboard_event_origin(1, 0x10);
        assert!(!foreign_injected.bypasses_engine());
        assert!(foreign_injected.resets_game_mode_recognizer());
        assert!(!foreign_injected.can_feed_game_mode_recognizer());

        let liuflow_injected = keyboard_event_origin(INJECTION_TAG, 0x10);
        assert!(liuflow_injected.bypasses_engine());
        assert!(liuflow_injected.resets_game_mode_recognizer());
        assert!(!liuflow_injected.can_feed_game_mode_recognizer());
    }

    #[test]
    fn shift_can_type_ascii_uppercase_without_breaking_game_mode_suffix() {
        assert!(!modifier_breaks_game_mode_command(VK_LSHIFT));
        assert!(!modifier_breaks_game_mode_command(VK_RSHIFT));
        assert!(modifier_breaks_game_mode_command(VK_LCONTROL));
        assert!(modifier_breaks_game_mode_command(VK_LMENU));
        assert!(modifier_breaks_game_mode_command(VK_LWIN));
    }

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
            Key::Shortcut
        );
        assert_eq!(
            map_key_with_modifiers(
                VK_OEM_PERIOD as u32,
                KeyModifiers {
                    alt: true,
                    ..KeyModifiers::default()
                }
            ),
            Key::Shortcut
        );
        assert_eq!(
            map_key_with_modifiers(
                VK_OEM_PERIOD as u32,
                KeyModifiers {
                    control: true,
                    ..KeyModifiers::default()
                }
            ),
            Key::Shortcut
        );
    }

    #[test]
    fn maps_unmodified_ascii_raw_punctuation_keys() {
        for (virtual_key, character) in [
            (VK_OEM_COMMA, ','),
            (VK_OEM_PERIOD, '.'),
            (VK_OEM_1, ';'),
            (VK_OEM_7, '\''),
        ] {
            assert_eq!(
                map_key_with_modifiers(virtual_key as u32, KeyModifiers::default()),
                Key::Character(character)
            );
        }
    }

    #[test]
    fn maps_physical_plus_and_minus_keys_for_zoom_commands() {
        assert_eq!(
            map_key_with_modifiers(
                VK_OEM_PLUS as u32,
                KeyModifiers {
                    shift: true,
                    ..KeyModifiers::default()
                }
            ),
            Key::Character('+')
        );
        assert_eq!(
            map_key_with_modifiers(VK_OEM_MINUS as u32, KeyModifiers::default()),
            Key::Character('-')
        );

        assert_eq!(
            map_key_with_modifiers(VK_OEM_PLUS as u32, KeyModifiers::default()),
            Key::Other
        );
        assert_eq!(
            map_key_with_modifiers(
                VK_OEM_MINUS as u32,
                KeyModifiers {
                    shift: true,
                    ..KeyModifiers::default()
                }
            ),
            Key::Other
        );
    }

    #[test]
    fn modified_ascii_punctuation_passes_through_without_cancelling_composition() {
        let punctuation = [VK_OEM_COMMA, VK_OEM_PERIOD, VK_OEM_1, VK_OEM_7];
        let modifiers = [
            KeyModifiers {
                shift: true,
                ..KeyModifiers::default()
            },
            KeyModifiers {
                control: true,
                ..KeyModifiers::default()
            },
            KeyModifiers {
                alt: true,
                ..KeyModifiers::default()
            },
            KeyModifiers {
                windows: true,
                ..KeyModifiers::default()
            },
        ];

        for virtual_key in punctuation {
            for modifier in modifiers {
                assert_eq!(
                    map_key_with_modifiers(virtual_key as u32, modifier),
                    Key::Shortcut
                );
            }
        }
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
            Key::Shortcut
        );
    }

    #[test]
    fn shift_space_pages_but_other_modified_space_passes_through() {
        assert_eq!(
            map_key_with_modifiers(
                VK_SPACE as u32,
                KeyModifiers {
                    control: true,
                    ..KeyModifiers::default()
                }
            ),
            Key::Shortcut
        );
        for modifiers in [
            KeyModifiers {
                control: true,
                shift: true,
                ..KeyModifiers::default()
            },
            KeyModifiers {
                alt: true,
                shift: true,
                ..KeyModifiers::default()
            },
            KeyModifiers {
                windows: true,
                shift: true,
                ..KeyModifiers::default()
            },
        ] {
            assert_eq!(
                map_key_with_modifiers(VK_SPACE as u32, modifiers),
                Key::Shortcut
            );
        }
        assert_eq!(
            map_key_with_modifiers(
                VK_SPACE as u32,
                KeyModifiers {
                    shift: true,
                    ..KeyModifiers::default()
                }
            ),
            Key::NextPage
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
            Key::Shortcut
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
    fn maps_unmodified_top_row_and_numpad_digits_to_zero_based_indices() {
        for digit in 0..=9u8 {
            assert_eq!(
                map_key_with_modifiers(0x30 + digit as u32, KeyModifiers::default()),
                Key::Digit(digit)
            );
            assert_eq!(
                map_key_with_modifiers(0x60 + digit as u32, KeyModifiers::default()),
                Key::Digit(digit)
            );
        }
    }

    #[test]
    fn modified_top_row_and_numpad_digits_are_not_selection_keys() {
        let modifiers = [
            KeyModifiers {
                control: true,
                ..KeyModifiers::default()
            },
            KeyModifiers {
                alt: true,
                ..KeyModifiers::default()
            },
            KeyModifiers {
                shift: true,
                ..KeyModifiers::default()
            },
            KeyModifiers {
                windows: true,
                ..KeyModifiers::default()
            },
        ];
        for digit in 0..=9u32 {
            for virtual_key in [0x30 + digit, 0x60 + digit] {
                for modifier in modifiers {
                    assert_eq!(
                        map_key_with_modifiers(virtual_key, modifier),
                        if modifier.control || modifier.alt || modifier.windows {
                            Key::Shortcut
                        } else {
                            Key::Other
                        }
                    );
                }
            }
        }
    }

    #[test]
    fn consumes_swallowed_selection_and_commit_repeats_after_composition_clears() {
        for key in [Key::Digit(2), Key::Space, Key::NextPage, Key::Enter] {
            assert!(should_consume_swallowed_repeat(key, true, false));
            assert!(should_consume_swallowed_repeat(key, true, true));
            assert!(!should_consume_swallowed_repeat(key, false, false));
        }
    }

    #[test]
    fn backspace_repeats_delete_while_composing_but_stop_after_clear() {
        assert!(!should_consume_swallowed_repeat(Key::Backspace, true, true));
        assert!(should_consume_swallowed_repeat(Key::Backspace, true, false));
        assert!(!should_consume_swallowed_repeat(
            Key::Character('a'),
            true,
            false
        ));
    }

    #[test]
    fn shift_tap_uses_wrapping_event_time_and_repeat_does_not_restart_it() {
        let mut tracker = ShiftTapTracker::default();
        let mut pressed = [false; 256];

        assert!(!tracker.update(VK_LSHIFT, true, u32::MAX - 100, &mut pressed));
        assert!(!tracker.update(VK_LSHIFT, true, u32::MAX - 20, &mut pressed));
        assert!(tracker.update(VK_LSHIFT, false, 100, &mut pressed));
    }

    #[test]
    fn long_shift_hold_does_not_make_a_tap() {
        let mut tracker = ShiftTapTracker::default();
        let mut pressed = [false; 256];

        tracker.update(VK_LSHIFT, true, 100, &mut pressed);
        tracker.update(VK_LSHIFT, true, 590, &mut pressed);

        assert!(!tracker.update(VK_LSHIFT, false, 600, &mut pressed));
    }

    #[test]
    fn another_physical_key_invalidates_a_shift_tap() {
        let mut tracker = ShiftTapTracker::default();
        let mut pressed = [false; 256];

        tracker.update(VK_LSHIFT, true, 100, &mut pressed);
        tracker.invalidate_pending();

        assert!(!tracker.update(VK_LSHIFT, false, 150, &mut pressed));
    }

    #[test]
    fn shortcut_modifier_invalidates_shift_tap_even_when_released_first() {
        let mut tracker = ShiftTapTracker::default();
        let mut pressed = [false; 256];

        tracker.update(VK_LCONTROL, true, 90, &mut pressed);
        tracker.update(VK_LSHIFT, true, 100, &mut pressed);
        tracker.update(VK_LCONTROL, false, 110, &mut pressed);

        assert!(!tracker.update(VK_LSHIFT, false, 120, &mut pressed));
    }

    #[test]
    fn left_right_and_generic_shortcut_modifiers_invalidate_shift_taps() {
        for modifier in [
            VK_CONTROL,
            VK_LCONTROL,
            VK_RCONTROL,
            VK_MENU,
            VK_LMENU,
            VK_RMENU,
            VK_LWIN,
            VK_RWIN,
        ] {
            let mut tracker = ShiftTapTracker::default();
            let mut pressed = [false; 256];
            tracker.update(VK_LSHIFT, true, 100, &mut pressed);

            tracker.update(modifier, true, 110, &mut pressed);
            assert!(pressed[modifier as usize]);
            tracker.update(modifier, false, 120, &mut pressed);
            assert!(!pressed[modifier as usize]);

            assert!(!tracker.update(VK_LSHIFT, false, 130, &mut pressed));
        }
    }

    #[test]
    fn overlapping_left_and_right_shift_taps_are_both_invalidated() {
        for release_order in [[VK_LSHIFT, VK_RSHIFT], [VK_RSHIFT, VK_LSHIFT]] {
            let mut tracker = ShiftTapTracker::default();
            let mut pressed = [false; 256];
            tracker.update(VK_LSHIFT, true, 100, &mut pressed);
            tracker.update(VK_RSHIFT, true, 120, &mut pressed);

            assert!(!tracker.update(release_order[0], false, 130, &mut pressed));
            assert!(!tracker.update(release_order[1], false, 140, &mut pressed));
        }
    }

    #[test]
    fn generic_shift_uses_scan_code_to_track_left_and_right_sides() {
        let left = normalize_virtual_key(VK_SHIFT as u32, 0x2a) as u16;
        let right = normalize_virtual_key(VK_SHIFT as u32, 0x36) as u16;
        assert_eq!(normalize_virtual_key(VK_SHIFT as u32, 0), VK_SHIFT as u32);

        let mut tracker = ShiftTapTracker::default();
        let mut pressed = [false; 256];
        tracker.update(left, true, 100, &mut pressed);
        assert!(tracker.update(left, false, 150, &mut pressed));
        tracker.update(right, true, 200, &mut pressed);
        assert!(tracker.update(right, false, 250, &mut pressed));
    }

    #[test]
    fn reconciliation_recovers_missed_shortcut_and_shift_releases() {
        let mut tracker = ShiftTapTracker::default();
        let mut pressed = [false; 256];
        tracker.update(VK_LCONTROL, true, 90, &mut pressed);
        let snapshot = [false; 256];

        reconcile_modifier_state(&mut tracker, &mut pressed, &snapshot, None);

        assert!(!pressed[VK_LCONTROL as usize]);
        assert_eq!(
            map_key_with_modifiers(
                b'A' as u32,
                KeyModifiers {
                    control: any_key_down(&[VK_CONTROL, VK_LCONTROL, VK_RCONTROL], &pressed),
                    ..KeyModifiers::default()
                }
            ),
            Key::Character('a')
        );

        tracker.update(VK_LSHIFT, true, 100, &mut pressed);
        reconcile_modifier_state(&mut tracker, &mut pressed, &snapshot, None);

        assert!(!pressed[VK_LSHIFT as usize]);
        assert!(!tracker.update(VK_LSHIFT, false, 150, &mut pressed));
    }

    #[test]
    fn reconciliation_excludes_current_modifier_key_until_its_event_is_applied() {
        let mut tracker = ShiftTapTracker::default();
        let mut pressed = [false; 256];
        let mut snapshot = [false; 256];
        snapshot[VK_LSHIFT as usize] = true;

        reconcile_modifier_state(&mut tracker, &mut pressed, &snapshot, Some(VK_LCONTROL));
        assert!(!pressed[VK_LCONTROL as usize]);
        assert!(pressed[VK_LSHIFT as usize]);
        tracker.update(VK_LCONTROL, true, 10, &mut pressed);
        assert!(pressed[VK_LCONTROL as usize]);

        snapshot[VK_LCONTROL as usize] = true;
        reconcile_modifier_state(&mut tracker, &mut pressed, &snapshot, Some(VK_LCONTROL));
        assert!(pressed[VK_LCONTROL as usize]);
        tracker.update(VK_LCONTROL, false, 20, &mut pressed);
        assert!(!pressed[VK_LCONTROL as usize]);
    }

    #[test]
    fn plain_ctrl_space_rejects_alt_windows_and_shift_modifiers() {
        assert!(is_plain_ctrl_space(KeyModifiers {
            control: true,
            ..KeyModifiers::default()
        }));
        for modifier in [
            KeyModifiers {
                control: true,
                alt: true,
                ..KeyModifiers::default()
            },
            KeyModifiers {
                control: true,
                windows: true,
                ..KeyModifiers::default()
            },
            KeyModifiers {
                control: true,
                shift: true,
                ..KeyModifiers::default()
            },
            KeyModifiers::default(),
        ] {
            assert!(!is_plain_ctrl_space(modifier));
        }
    }

    #[test]
    fn disabled_ctrl_space_setting_passes_space_press_and_release() {
        let mut tracker = CtrlSpaceKeyTracker::default();

        assert_eq!(
            tracker.update(true, false, true),
            CtrlSpaceAction::PassThrough
        );
        assert_eq!(
            tracker.update(false, false, false),
            CtrlSpaceAction::PassThrough
        );
    }

    #[test]
    fn modified_space_press_does_not_become_ctrl_space_on_a_repeat() {
        let mut tracker = CtrlSpaceKeyTracker::default();

        assert_eq!(
            tracker.update(true, true, false),
            CtrlSpaceAction::PassThrough
        );
        assert_eq!(
            tracker.update(true, true, true),
            CtrlSpaceAction::PassThrough
        );
        assert_eq!(
            tracker.update(false, true, true),
            CtrlSpaceAction::PassThrough
        );
    }

    #[test]
    fn ctrl_space_switches_once_and_consumes_repeats_and_key_up() {
        let mut tracker = CtrlSpaceKeyTracker::default();

        assert_eq!(
            tracker.update(true, true, true),
            CtrlSpaceAction::ToggleMode
        );
        assert_eq!(tracker.update(true, true, true), CtrlSpaceAction::Consume);
        assert_eq!(tracker.update(true, true, false), CtrlSpaceAction::Consume);
        assert_eq!(
            tracker.update(false, false, false),
            CtrlSpaceAction::Consume
        );
        assert_eq!(
            tracker.update(false, true, false),
            CtrlSpaceAction::PassThrough
        );
    }
}
