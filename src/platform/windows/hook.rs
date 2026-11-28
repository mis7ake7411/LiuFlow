use std::{
    mem::{size_of, zeroed},
    ptr::null,
    sync::atomic::{AtomicBool, Ordering},
};

use windows_sys::Win32::{
    Foundation::{GetLastError, HWND, LPARAM, LRESULT, WPARAM},
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentProcessId},
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, GetKeyState, VK_BACK, VK_CAPITAL, VK_CONTROL, VK_ESCAPE, VK_LCONTROL,
            VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_OEM_1, VK_OEM_7, VK_OEM_COMMA, VK_OEM_MINUS,
            VK_OEM_PERIOD, VK_OEM_PLUS, VK_RCONTROL, VK_RETURN, VK_RMENU, VK_RSHIFT, VK_RWIN,
            VK_SHIFT, VK_SPACE,
        },
        WindowsAndMessaging::{
            CallNextHookEx, GUITHREADINFO, GWL_STYLE, GetClassNameW, GetForegroundWindow,
            GetGUIThreadInfo, GetWindowLongW, GetWindowThreadProcessId, HHOOK, KBDLLHOOKSTRUCT,
            PostMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_KEYDOWN,
            WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
        },
    },
};

use liuflow::core::engine::{Action, Engine, Key, Mode};

use super::{
    browser_focus::{self, ProbeResult},
    runtime::{
        FocusTarget, RUNTIME, WM_REFRESH, WM_RUN_COMMAND, WM_SET_GAME_MODE, command_message_id,
    },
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum CtrlSpaceAction {
    PassThrough,
    Consume,
    ToggleMode,
}

#[derive(Default)]
pub(super) struct CtrlSpaceKeyTracker {
    space_down: bool,
    swallowed_space: bool,
}

impl CtrlSpaceKeyTracker {
    pub(super) fn reset(&mut self) {
        self.space_down = false;
        self.swallowed_space = false;
    }

    pub(super) fn update(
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

const GAME_MODE_LOCK_SEQUENCE: &str = ",,,lock";
pub(super) const GAME_MODE_UNLOCK_SUFFIX: &str = ",,,unlock";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum GameModeSequence {
    Lock,
    Unlock,
}

pub(super) struct GameModeCommandRecognizer {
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
    pub(super) fn begin_lock_suffix(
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

    pub(super) fn is_lock_pending(&self) -> bool {
        self.sequence == Some(GameModeSequence::Lock)
    }

    pub(super) fn observe_lock_suffix_keydown(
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

    pub(super) fn observe_unlock_keydown(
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

    pub(super) fn release_key(&mut self, virtual_key: u16) {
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

    pub(super) fn reset(&mut self) {
        self.suffix.clear();
        self.foreground = None;
        self.lock_focus = None;
        self.sequence = None;
        self.keys_down.fill(false);
    }
}

pub(super) fn mode_switch_allowed(engine_enabled: bool, game_mode: bool) -> bool {
    engine_enabled && !game_mode
}

fn is_plain_ctrl_space(modifiers: KeyModifiers) -> bool {
    modifiers.control && !modifiers.alt && !modifiers.windows && !modifiers.shift
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CtrlSpaceModeSwitchOutcome {
    Toggled,
    CancelledComposition,
}

fn apply_ctrl_space_mode_switch(
    engine: &mut Engine,
    expected_target: Option<FocusTarget>,
    current_target: Option<FocusTarget>,
) -> CtrlSpaceModeSwitchOutcome {
    if shift_toggle_decision(engine.code().is_some(), expected_target, current_target)
        == ShiftToggleDecision::CancelComposition
    {
        let enabled = engine.enabled();
        engine.set_enabled(enabled);
        return CtrlSpaceModeSwitchOutcome::CancelledComposition;
    }

    let _discarded_raw_code = engine.toggle_mode();
    CtrlSpaceModeSwitchOutcome::Toggled
}

unsafe extern "system" fn keyboard_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code < 0 || lparam == 0 {
        return unsafe { CallNextHookEx(0, code, wparam, lparam) };
    }
    let event = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
    let event_origin = keyboard_event_origin(event.dwExtraInfo, event.flags);
    if event_origin.resets_game_mode_recognizer() {
        RUNTIME.with(|state| {
            if let Some(runtime) = state.borrow_mut().as_mut() {
                runtime.game_mode_commands.reset();
            }
        });
    }
    if event_origin.bypasses_engine() {
        return unsafe { CallNextHookEx(0, code, wparam, lparam) };
    }

    let key_message = wparam as u32;
    let is_down = matches!(key_message, WM_KEYDOWN | WM_SYSKEYDOWN);
    let is_up = matches!(key_message, WM_KEYUP | WM_SYSKEYUP);
    if !is_down && !is_up {
        return unsafe { CallNextHookEx(0, code, wparam, lparam) };
    }

    let virtual_key = normalize_virtual_key(event.vkCode, event.scanCode);
    let vk = virtual_key as usize;
    if vk >= 256 {
        return unsafe { CallNextHookEx(0, code, wparam, lparam) };
    }
    let modifier_event = is_modifier_key(virtual_key).then_some(virtual_key as u16);
    RUNTIME.with(|state| {
        if let Some(runtime) = state.borrow_mut().as_mut() {
            let snapshot = physical_modifier_snapshot(modifier_event);
            reconcile_modifier_state(
                &mut runtime.shift_taps,
                &mut runtime.modifier_keys_down,
                &snapshot,
                modifier_event,
            );
            if let Some(modifier) = modifier_event {
                let shift_tap = runtime.shift_taps.update(
                    modifier,
                    is_down,
                    event.time,
                    &mut runtime.modifier_keys_down,
                );
                if modifier_breaks_game_mode_command(modifier) {
                    runtime.game_mode_commands.reset();
                }
                if runtime.game_mode {
                    runtime.shift_taps.invalidate_pending();
                }
                if shift_tap
                    && mode_switch_allowed(runtime.engine.enabled(), runtime.game_mode)
                    && runtime.mode_switch.shift_enabled()
                {
                    toggle_mode_from_shift(runtime);
                }
            }
        }
    });
    if modifier_event.is_some() {
        return unsafe { CallNextHookEx(0, code, wparam, lparam) };
    }

    let game_mode_result = RUNTIME.with(|state| {
        let mut binding = state.borrow_mut();
        let Some(runtime) = binding.as_mut() else {
            return None;
        };
        if !runtime.game_mode {
            return None;
        }

        if is_up {
            runtime.game_mode_commands.release_key(virtual_key as u16);
            let swallowed_command_key = runtime.command_key_repeat.release(vk);
            let swallowed = runtime.swallowed_keys[vk] || swallowed_command_key;
            runtime.swallowed_keys[vk] = false;
            Some(swallowed)
        } else {
            let key = map_key(virtual_key, event.flags, &runtime.modifier_keys_down);
            let modifiers = key_modifiers(virtual_key, event.flags, &runtime.modifier_keys_down);
            let shortcut_modifiers_clear =
                !modifiers.control && !modifiers.alt && !modifiers.windows;
            let foreground = unsafe { GetForegroundWindow() };
            if event_origin.can_feed_game_mode_recognizer()
                && runtime.game_mode_commands.observe_unlock_keydown(
                    foreground,
                    virtual_key as u16,
                    key,
                    shortcut_modifiers_clear,
                )
            {
                post_game_mode_change(runtime, false);
            }
            Some(false)
        }
    });
    if let Some(swallowed) = game_mode_result {
        return if swallowed {
            1
        } else {
            unsafe { CallNextHookEx(0, code, wparam, lparam) }
        };
    }

    RUNTIME.with(|state| {
        if let Some(runtime) = state.borrow_mut().as_mut() {
            runtime.shift_taps.invalidate_pending();
        }
    });

    if virtual_key as u16 == VK_SPACE {
        let ctrl_space_action = RUNTIME.with(|state| {
            let mut binding = state.borrow_mut();
            let Some(runtime) = binding.as_mut() else {
                return CtrlSpaceAction::PassThrough;
            };
            let modifiers = key_modifiers(virtual_key, event.flags, &runtime.modifier_keys_down);
            let shortcut_enabled = runtime.engine.enabled()
                && mode_switch_allowed(runtime.engine.enabled(), runtime.game_mode)
                && runtime.mode_switch == super::runtime::ModeSwitchShortcut::CtrlSpace;
            let action = runtime.ctrl_space_keys.update(
                is_down,
                shortcut_enabled,
                is_plain_ctrl_space(modifiers),
            );
            if action == CtrlSpaceAction::ToggleMode {
                toggle_mode_from_ctrl_space(runtime);
            }
            action
        });
        match ctrl_space_action {
            CtrlSpaceAction::ToggleMode | CtrlSpaceAction::Consume => return 1,
            CtrlSpaceAction::PassThrough => {}
        }
    }

    if is_up {
        let swallowed = RUNTIME.with(|state| {
            let mut binding = state.borrow_mut();
            let Some(runtime) = binding.as_mut() else {
                return false;
            };
            runtime.game_mode_commands.release_key(virtual_key as u16);
            let swallowed_command_key = runtime.command_key_repeat.release(vk);
            let swallowed = runtime.swallowed_keys[vk] || swallowed_command_key;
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
        if runtime.command_key_repeat.swallows_keydown(vk) {
            result = 1;
            return;
        }
        if !runtime.engine.enabled() {
            runtime.game_mode_commands.reset();
            return;
        }

        let was_swallowed = runtime.swallowed_keys[vk];
        let key = map_key(virtual_key, event.flags, &runtime.modifier_keys_down);
        let composing = runtime.engine.code().is_some();
        if !composing && should_consume_swallowed_repeat(key, was_swallowed, composing) {
            result = 1;
            return;
        }
        let focus_observation = (matches!(key, Key::Character(_))
            || (composing && !matches!(key, Key::Shortcut)))
        .then(current_focus_observation);

        if matches!(key, Key::Character(_))
            && runtime
                .focus_passthrough
                .must_pass_through(focus_observation.expect("character needs focus state"))
        {
            runtime.game_mode_commands.reset();
            return;
        }

        if composing {
            if !matches!(key, Key::Shortcut) {
                let observation = focus_observation.expect("composing key needs focus state");
                if !focus_observation_matches(observation, runtime.target) {
                    runtime.engine.set_enabled(true);
                    runtime.target = None;
                    runtime.status = "組字已取消：前景視窗或焦點已變更。".to_owned();
                    runtime.game_mode_commands.reset();
                    if matches!(key, Key::Character(_)) && !was_swallowed {
                        remember_focus_passthrough(runtime, observation);
                    }
                    unsafe { PostMessageW(runtime.main_window, WM_REFRESH, 0, 0) };
                    result = if was_swallowed { 1 } else { 0 };
                    return;
                }
            }
        } else if matches!(key, Key::Character(_)) {
            let observation = focus_observation.expect("character needs focus state");
            let Some(target) = observation.editable_target() else {
                remember_focus_passthrough(runtime, observation);
                runtime.game_mode_commands.reset();
                return;
            };
            runtime.target = Some(target);
        } else {
            runtime.game_mode_commands.reset();
            return;
        }

        if should_consume_swallowed_repeat(key, was_swallowed, composing) {
            result = 1;
            return;
        }

        let action = runtime.engine.process(key);
        match action {
            Action::PassThrough => {
                runtime.game_mode_commands.reset();
                if was_swallowed {
                    result = 1;
                }
            }
            Action::Updated => {
                runtime.swallowed_keys[vk] = true;
                result = 1;
                if event_origin.can_feed_game_mode_recognizer()
                    && runtime.game_mode_commands.is_lock_pending()
                {
                    if runtime.engine.enabled() && runtime.engine.mode() == Mode::Chinese {
                        let foreground = unsafe { GetForegroundWindow() };
                        if runtime.game_mode_commands.observe_lock_suffix_keydown(
                            foreground,
                            focus_observation.and_then(FocusObservation::editable_target),
                            virtual_key as u16,
                            key,
                            true,
                        ) {
                            post_game_mode_change(runtime, true);
                        }
                    } else {
                        runtime.game_mode_commands.reset();
                    }
                }
            }
            Action::Cancelled => {
                runtime.game_mode_commands.reset();
                runtime.swallowed_keys[vk] = true;
                runtime.target = None;
                result = 1;
            }
            Action::CancelledPassThrough => {
                runtime.game_mode_commands.reset();
                runtime.target = None;
                result = if was_swallowed { 1 } else { 0 };
            }
            Action::Commit(text) => {
                runtime.game_mode_commands.reset();
                runtime.swallowed_keys[vk] = true;
                let target = runtime.target.take();
                match target {
                    Some(target) if current_focus_target() == Some(target) => {
                        super::runtime::enqueue_commit(runtime, target, text, "送字已排程。");
                    }
                    _ => {
                        runtime.status = "送字前焦點已變更，已取消且未重送。".to_owned();
                    }
                }
                result = 1;
            }
            Action::Command(command) => {
                runtime.game_mode_commands.reset();
                runtime.swallowed_keys[vk] = true;
                runtime.command_key_repeat.begin(vk);
                let command_focus = runtime.target;
                runtime.target = None;
                if command == liuflow::core::engine::Command::LongWindow
                    && event_origin.can_feed_game_mode_recognizer()
                {
                    let foreground = unsafe { GetForegroundWindow() };
                    runtime.game_mode_commands.begin_lock_suffix(
                        foreground,
                        command_focus,
                        key,
                        virtual_key as u16,
                    );
                }
                let posted = unsafe {
                    PostMessageW(
                        runtime.main_window,
                        WM_RUN_COMMAND,
                        command_message_id(command),
                        0,
                    )
                };
                if posted == 0 {
                    let error = unsafe { GetLastError() };
                    runtime.status =
                        format!("快速命令無法排入執行（Windows 錯誤碼 {error}）；命令文字未送出。");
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

fn is_injected_event(flags: u32) -> bool {
    flags & (0x10 | 0x02) != 0
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum KeyboardEventOrigin {
    Physical,
    ForeignInjected,
    LiuFlowInjected,
}

impl KeyboardEventOrigin {
    fn bypasses_engine(self) -> bool {
        self == Self::LiuFlowInjected
    }

    fn resets_game_mode_recognizer(self) -> bool {
        self != Self::Physical
    }

    fn can_feed_game_mode_recognizer(self) -> bool {
        self == Self::Physical
    }
}

fn keyboard_event_origin(extra_info: usize, flags: u32) -> KeyboardEventOrigin {
    if extra_info == INJECTION_TAG {
        KeyboardEventOrigin::LiuFlowInjected
    } else if is_injected_event(flags) {
        KeyboardEventOrigin::ForeignInjected
    } else {
        KeyboardEventOrigin::Physical
    }
}

fn modifier_breaks_game_mode_command(virtual_key: u16) -> bool {
    !is_shift_key(virtual_key)
}

fn post_game_mode_change(runtime: &mut super::runtime::Runtime, locked: bool) {
    let posted = unsafe {
        PostMessageW(
            runtime.main_window,
            WM_SET_GAME_MODE,
            usize::from(locked),
            0,
        )
    };
    if posted == 0 {
        let error = unsafe { GetLastError() };
        runtime.status = format!("遊戲模式切換無法排入執行（Windows 錯誤碼 {error}）。");
        unsafe { PostMessageW(runtime.main_window, WM_REFRESH, 0, 0) };
    }
}

fn remember_focus_passthrough(
    runtime: &mut super::runtime::Runtime,
    observation: FocusObservation,
) {
    let changed = runtime
        .focus_passthrough
        .block_after_passthrough(observation);
    if changed
        && matches!(
            observation,
            FocusObservation::Unavailable { .. } | FocusObservation::Timeout { .. }
        )
    {
        runtime.status = "焦點探測逾時或不可用；字元已交由前景程式。".to_owned();
        unsafe { PostMessageW(runtime.main_window, WM_REFRESH, 0, 0) };
    }
}

fn toggle_mode_from_shift(runtime: &mut super::runtime::Runtime) {
    runtime.game_mode_commands.reset();
    let composing = runtime.engine.code().is_some();
    let current_target = current_focus_target();
    if shift_toggle_decision(composing, runtime.target, current_target)
        == ShiftToggleDecision::CancelComposition
    {
        runtime.engine.set_enabled(true);
        runtime.target = None;
        runtime.status = "組字已取消：前景視窗或焦點已變更，未切換模式。".to_owned();
        unsafe { PostMessageW(runtime.main_window, WM_REFRESH, 0, 0) };
        return;
    }

    let original_target = runtime.target;
    let raw_code = runtime.engine.toggle_mode();
    runtime.target = None;
    runtime.focus_passthrough.reset();

    if let Some(raw_code) = raw_code {
        let target = original_target.filter(|target| current_focus_target() == Some(*target));
        if let Some(target) = target {
            super::runtime::enqueue_commit(
                runtime,
                target,
                raw_code,
                "已切換至英文模式，原碼送字已排程。",
            );
        } else {
            runtime.status = "組字已取消：前景視窗或焦點已變更，未送出原碼。".to_owned();
        }
    } else {
        runtime.status = match runtime.engine.mode() {
            liuflow::core::engine::Mode::Chinese => "已切換至中文模式。".to_owned(),
            liuflow::core::engine::Mode::English => "已切換至英文模式。".to_owned(),
        };
    }

    unsafe { PostMessageW(runtime.main_window, WM_REFRESH, 0, 0) };
}

fn toggle_mode_from_ctrl_space(runtime: &mut super::runtime::Runtime) {
    runtime.game_mode_commands.reset();
    let current_target = current_focus_target();
    let outcome = apply_ctrl_space_mode_switch(&mut runtime.engine, runtime.target, current_target);
    runtime.target = None;
    super::runtime::clear_pending_commits(runtime);
    if outcome == CtrlSpaceModeSwitchOutcome::Toggled {
        runtime.focus_passthrough.reset();
    }
    runtime.status = match outcome {
        CtrlSpaceModeSwitchOutcome::Toggled => match runtime.engine.mode() {
            Mode::Chinese => "已切換至中文模式。".to_owned(),
            Mode::English => "已切換至英文模式。".to_owned(),
        },
        CtrlSpaceModeSwitchOutcome::CancelledComposition => {
            "組字已取消：前景視窗或焦點已變更，未切換模式。".to_owned()
        }
    };
    unsafe { PostMessageW(runtime.main_window, WM_REFRESH, 0, 0) };
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ShiftToggleDecision {
    ToggleMode,
    CancelComposition,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FocusObservation {
    Editable(FocusTarget),
    Ineligible(FocusTarget),
    Unavailable { foreground: HWND },
    Timeout { foreground: HWND },
    NoTarget { foreground: Option<HWND> },
}

impl FocusObservation {
    fn foreground(self) -> Option<HWND> {
        match self {
            Self::Editable(target) | Self::Ineligible(target) => Some(target.foreground),
            Self::Unavailable { foreground } | Self::Timeout { foreground } => Some(foreground),
            Self::NoTarget { foreground } => foreground,
        }
    }

    fn editable_target(self) -> Option<FocusTarget> {
        match self {
            Self::Editable(target) => Some(target),
            Self::Ineligible(_)
            | Self::Unavailable { .. }
            | Self::Timeout { .. }
            | Self::NoTarget { .. } => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BlockedFocus {
    Target(FocusTarget),
    Foreground(HWND),
}

#[derive(Default)]
pub(super) struct FocusPassThroughGuard {
    blocked: Option<BlockedFocus>,
}

impl FocusPassThroughGuard {
    pub(super) fn must_pass_through(&mut self, observation: FocusObservation) -> bool {
        let Some(blocked) = self.blocked else {
            return false;
        };
        if blocked_focus_matches(blocked, observation) {
            true
        } else {
            self.blocked = None;
            false
        }
    }

    pub(super) fn block_after_passthrough(&mut self, observation: FocusObservation) -> bool {
        let blocked = match observation {
            FocusObservation::Editable(target) | FocusObservation::Ineligible(target) => {
                Some(BlockedFocus::Target(target))
            }
            FocusObservation::Unavailable { foreground }
            | FocusObservation::Timeout { foreground } => {
                Some(BlockedFocus::Foreground(foreground))
            }
            FocusObservation::NoTarget {
                foreground: Some(foreground),
            } => Some(BlockedFocus::Foreground(foreground)),
            FocusObservation::NoTarget { foreground: None } => None,
        };
        let changed = self.blocked != blocked;
        self.blocked = blocked;
        changed
    }

    pub(super) fn reset(&mut self) {
        self.blocked = None;
    }
}

fn blocked_focus_matches(blocked: BlockedFocus, current: FocusObservation) -> bool {
    match blocked {
        BlockedFocus::Target(previous) => match current {
            FocusObservation::Editable(target) | FocusObservation::Ineligible(target) => {
                target == previous
            }
            FocusObservation::Unavailable { .. }
            | FocusObservation::Timeout { .. }
            | FocusObservation::NoTarget { .. } => current
                .foreground()
                .map_or(true, |foreground| foreground == previous.foreground),
        },
        BlockedFocus::Foreground(previous) => current
            .foreground()
            .map_or(true, |foreground| foreground == previous),
    }
}

fn focus_observation_matches(observation: FocusObservation, expected: Option<FocusTarget>) -> bool {
    observation.editable_target() == expected
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Win32EditRoute {
    Editable,
    Ineligible,
    UseUia,
    Unavailable,
}

fn classify_win32_edit_route(class_name: Option<&str>, style: Option<u32>) -> Win32EditRoute {
    let Some(class_name) = class_name else {
        return Win32EditRoute::Unavailable;
    };
    if matches!(
        class_name,
        "Edit" | "RichEdit20W" | "RICHEDIT50W" | "RichEditD2DPT"
    ) {
        if style.is_some_and(is_supported_edit_style) {
            Win32EditRoute::Editable
        } else {
            Win32EditRoute::Ineligible
        }
    } else {
        Win32EditRoute::UseUia
    }
}

static UIA_READY: AtomicBool = AtomicBool::new(false);

pub(super) fn set_uia_ready(ready: bool) {
    UIA_READY.store(ready, Ordering::Release);
}

fn shift_toggle_decision(
    composing: bool,
    expected_target: Option<FocusTarget>,
    current_target: Option<FocusTarget>,
) -> ShiftToggleDecision {
    if composing
        && !matches!((expected_target, current_target), (Some(expected), Some(current)) if expected == current)
    {
        ShiftToggleDecision::CancelComposition
    } else {
        ShiftToggleDecision::ToggleMode
    }
}

pub(super) fn current_focus_target() -> Option<FocusTarget> {
    current_focus_observation().editable_target()
}

pub(super) fn current_focus_observation() -> FocusObservation {
    unsafe {
        let foreground = GetForegroundWindow();
        if foreground == 0 {
            return FocusObservation::NoTarget { foreground: None };
        }
        let mut process_id = 0u32;
        let thread_id = GetWindowThreadProcessId(foreground, &mut process_id);
        if thread_id == 0 || process_id == 0 {
            return FocusObservation::Unavailable { foreground };
        }
        if process_id == GetCurrentProcessId() {
            return FocusObservation::NoTarget {
                foreground: Some(foreground),
            };
        }

        let mut information: GUITHREADINFO = zeroed();
        information.cbSize = size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(thread_id, &mut information) == 0 || information.hwndFocus == 0 {
            return FocusObservation::Unavailable { foreground };
        }

        let mut focused_process_id = 0u32;
        GetWindowThreadProcessId(information.hwndFocus, &mut focused_process_id);
        if focused_process_id != process_id || focused_process_id == 0 {
            return FocusObservation::Unavailable { foreground };
        }

        let mut class_name = [0u16; 64];
        let count = GetClassNameW(
            information.hwndFocus,
            class_name.as_mut_ptr(),
            class_name.len() as i32,
        );
        if count <= 0 {
            return FocusObservation::Unavailable { foreground };
        }
        let class_name = String::from_utf16_lossy(&class_name[..count as usize]);
        let route = classify_win32_edit_route(
            Some(&class_name),
            Some(GetWindowLongW(information.hwndFocus, GWL_STYLE) as u32),
        );

        match route {
            Win32EditRoute::Editable => FocusObservation::Editable(FocusTarget::win32(
                foreground,
                information.hwndFocus,
                process_id,
            )),
            Win32EditRoute::Ineligible => FocusObservation::Ineligible(FocusTarget::win32(
                foreground,
                information.hwndFocus,
                process_id,
            )),
            Win32EditRoute::Unavailable => FocusObservation::Unavailable { foreground },
            Win32EditRoute::UseUia => {
                if !UIA_READY.load(Ordering::Acquire) {
                    return FocusObservation::Unavailable { foreground };
                }
                match browser_focus::probe_foreground_edit(foreground) {
                    ProbeResult::Editable(token) => FocusObservation::Editable(FocusTarget::uia(
                        foreground,
                        information.hwndFocus,
                        process_id,
                        token,
                    )),
                    ProbeResult::Ineligible(token) => FocusObservation::Ineligible(
                        FocusTarget::uia(foreground, information.hwndFocus, process_id, token),
                    ),
                    ProbeResult::Unavailable => FocusObservation::Unavailable { foreground },
                    ProbeResult::Timeout => FocusObservation::Timeout { foreground },
                }
            }
        }
    }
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

fn map_key(virtual_key: u32, flags: u32, pressed: &[bool; 256]) -> Key {
    map_key_with_modifiers(virtual_key, key_modifiers(virtual_key, flags, pressed))
}

fn key_modifiers(virtual_key: u32, flags: u32, pressed: &[bool; 256]) -> KeyModifiers {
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
pub(super) struct ShiftTapTracker {
    taps: [Option<ShiftTap>; 256],
}

impl Default for ShiftTapTracker {
    fn default() -> Self {
        Self { taps: [None; 256] }
    }
}

impl ShiftTapTracker {
    pub(super) fn reset(&mut self) {
        self.taps = [None; 256];
    }

    pub(super) fn update(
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

    pub(super) fn invalidate_pending(&mut self) {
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

fn normalize_virtual_key(virtual_key: u32, scan_code: u32) -> u32 {
    if virtual_key != VK_SHIFT as u32 {
        return virtual_key;
    }
    match scan_code {
        0x2a => VK_LSHIFT as u32,
        0x36 => VK_RSHIFT as u32,
        _ => virtual_key,
    }
}

fn should_consume_swallowed_repeat(key: Key, was_swallowed: bool, composing: bool) -> bool {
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

fn physical_modifier_snapshot(current_event: Option<u16>) -> [bool; 256] {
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

fn reconcile_modifier_state(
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
    use liuflow::core::dictionary::Dictionary;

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
    fn rejects_zero_password_and_read_only_edit_styles() {
        assert!(!is_supported_edit_style(0));
        assert!(!is_supported_edit_style(0x20));
        assert!(!is_supported_edit_style(0x0800));
        assert!(is_supported_edit_style(0x4000_0000));
    }

    #[test]
    fn standard_password_and_read_only_edits_never_fall_back_to_uia() {
        assert_eq!(
            classify_win32_edit_route(Some("Edit"), Some(0x20)),
            Win32EditRoute::Ineligible
        );
        assert_eq!(
            classify_win32_edit_route(Some("Edit"), Some(0x0800)),
            Win32EditRoute::Ineligible
        );
        assert_eq!(
            classify_win32_edit_route(Some("RichEdit20W"), Some(0x20)),
            Win32EditRoute::Ineligible
        );
        assert_eq!(
            classify_win32_edit_route(Some("Chrome_RenderWidgetHostHWND"), Some(0)),
            Win32EditRoute::UseUia
        );
    }

    #[test]
    fn browser_focus_identity_uses_uia_token_instead_of_shared_hwnd() {
        let first = FocusTarget {
            foreground: 1,
            focus: 2,
            process_id: 3,
            uia_token: Some(super::super::browser_focus::test_element_token(10)),
        };
        let same_element = FocusTarget { focus: 99, ..first };
        let other_element = FocusTarget {
            uia_token: Some(super::super::browser_focus::test_element_token(11)),
            ..first
        };

        assert_eq!(first, same_element);
        assert_ne!(first, other_element);
    }

    #[test]
    fn ineligible_first_key_blocks_following_key_in_same_uia_element() {
        let target = FocusTarget {
            foreground: 1,
            focus: 2,
            process_id: 3,
            uia_token: Some(super::super::browser_focus::test_element_token(10)),
        };
        let mut guard = FocusPassThroughGuard::default();

        guard.block_after_passthrough(FocusObservation::Ineligible(target));

        assert!(guard.must_pass_through(FocusObservation::Editable(target)));
    }

    #[test]
    fn a_different_uia_token_can_retry_with_the_current_first_key() {
        let old = FocusTarget {
            foreground: 1,
            focus: 2,
            process_id: 3,
            uia_token: Some(super::super::browser_focus::test_element_token(10)),
        };
        let new = FocusTarget {
            uia_token: Some(super::super::browser_focus::test_element_token(11)),
            ..old
        };
        let mut guard = FocusPassThroughGuard::default();
        guard.block_after_passthrough(FocusObservation::Ineligible(old));

        assert!(!guard.must_pass_through(FocusObservation::Editable(new)));
    }

    #[test]
    fn unknown_uia_focus_stays_blocked_for_the_same_foreground_window() {
        let target = FocusTarget {
            foreground: 1,
            focus: 2,
            process_id: 3,
            uia_token: Some(super::super::browser_focus::test_element_token(10)),
        };
        let mut guard = FocusPassThroughGuard::default();
        guard.block_after_passthrough(FocusObservation::Timeout { foreground: 1 });

        assert!(guard.must_pass_through(FocusObservation::Editable(target)));
        assert!(
            !guard.must_pass_through(FocusObservation::Editable(FocusTarget {
                foreground: 4,
                ..target
            }))
        );
    }

    #[test]
    fn focus_switch_without_an_editable_target_blocks_until_foreground_changes() {
        let same_foreground = FocusObservation::NoTarget {
            foreground: Some(4),
        };
        let mut guard = FocusPassThroughGuard::default();

        guard.block_after_passthrough(same_foreground);

        assert!(guard.must_pass_through(same_foreground));
        assert!(guard.must_pass_through(FocusObservation::Timeout { foreground: 4 }));
        assert!(!guard.must_pass_through(FocusObservation::NoTarget {
            foreground: Some(5),
        }));
    }

    #[test]
    fn a_changed_composition_focus_is_not_a_valid_target() {
        let target = FocusTarget {
            foreground: 1,
            focus: 2,
            process_id: 3,
            uia_token: Some(super::super::browser_focus::test_element_token(10)),
        };
        let other_dom_element = FocusTarget {
            uia_token: Some(super::super::browser_focus::test_element_token(11)),
            ..target
        };

        assert!(focus_observation_matches(
            FocusObservation::Editable(target),
            Some(target)
        ));
        assert!(!focus_observation_matches(
            FocusObservation::Editable(other_dom_element),
            Some(target)
        ));
        assert!(!focus_observation_matches(
            FocusObservation::Timeout { foreground: 1 },
            Some(target)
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
    fn shift_tap_with_changed_composition_focus_cancels_without_switching_mode() {
        let target = FocusTarget {
            foreground: 1,
            focus: 2,
            process_id: 3,
            uia_token: None,
        };
        let changed = FocusTarget { focus: 4, ..target };

        assert_eq!(
            shift_toggle_decision(true, Some(target), Some(changed)),
            ShiftToggleDecision::CancelComposition
        );
        assert_eq!(
            shift_toggle_decision(true, Some(target), Some(target)),
            ShiftToggleDecision::ToggleMode
        );
        assert_eq!(
            shift_toggle_decision(false, None, None),
            ShiftToggleDecision::ToggleMode
        );
        assert_eq!(
            shift_toggle_decision(true, None, None),
            ShiftToggleDecision::CancelComposition
        );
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

    #[test]
    fn ctrl_space_mode_switch_discards_raw_code_and_clears_composition() {
        let dictionary = Dictionary::from_json_str(r#"{"chardefs":{"a":["啊"]}}"#)
            .expect("test dictionary should be valid");
        let mut engine = Engine::new(dictionary);
        engine.set_enabled(true);
        assert_eq!(engine.process(Key::Character('a')), Action::Updated);
        assert_eq!(engine.code(), Some("a"));
        let target = FocusTarget {
            foreground: 1,
            focus: 2,
            process_id: 3,
            uia_token: None,
        };

        assert_eq!(
            apply_ctrl_space_mode_switch(&mut engine, Some(target), Some(target)),
            CtrlSpaceModeSwitchOutcome::Toggled
        );
        assert_eq!(engine.mode(), Mode::English);
        assert_eq!(engine.code(), None);
    }

    #[test]
    fn ctrl_space_cancels_composition_without_switching_after_focus_changes() {
        let dictionary = Dictionary::from_json_str(r#"{"chardefs":{"a":["啊"]}}"#)
            .expect("test dictionary should be valid");
        let mut engine = Engine::new(dictionary);
        engine.set_enabled(true);
        assert_eq!(engine.process(Key::Character('a')), Action::Updated);
        let target = FocusTarget {
            foreground: 1,
            focus: 2,
            process_id: 3,
            uia_token: None,
        };
        let changed_target = FocusTarget { focus: 4, ..target };

        assert_eq!(
            apply_ctrl_space_mode_switch(&mut engine, Some(target), Some(changed_target)),
            CtrlSpaceModeSwitchOutcome::CancelledComposition
        );
        assert_eq!(engine.mode(), Mode::Chinese);
        assert_eq!(engine.code(), None);
    }
}
