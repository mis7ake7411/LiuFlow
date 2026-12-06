use std::{
    mem::{size_of, zeroed},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use windows_sys::Win32::{
    Foundation::HWND,
    System::Threading::GetCurrentProcessId,
    UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, IsWindowEnabled, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1,
        VK_XBUTTON2,
    },
    UI::WindowsAndMessaging::{
        GUITHREADINFO, GWL_STYLE, GetClassNameW, GetForegroundWindow, GetGUIThreadInfo,
        GetWindowLongW, GetWindowThreadProcessId, IsChild, SMTO_ABORTIFHUNG, SendMessageTimeoutW,
    },
};

use super::super::browser_focus::{self, ProbeResult};
use super::compatibility;
use super::own_edit;

#[derive(Clone, Copy, Debug)]
pub(in crate::platform::windows) struct FocusTarget {
    pub(in crate::platform::windows) foreground: HWND,
    pub(in crate::platform::windows) focus: HWND,
    pub(in crate::platform::windows) process_id: u32,
    pub(in crate::platform::windows) uia_token: Option<super::super::browser_focus::ElementToken>,
    compatibility_epoch: Option<u64>,
}

impl PartialEq for FocusTarget {
    fn eq(&self, other: &Self) -> bool {
        if self.foreground != other.foreground
            || self.process_id != other.process_id
            || self.compatibility_epoch != other.compatibility_epoch
        {
            return false;
        }

        match (self.uia_token, other.uia_token) {
            (Some(left), Some(right)) => left == right,
            (None, None) => self.focus == other.focus,
            _ => false,
        }
    }
}

impl Eq for FocusTarget {}

impl FocusTarget {
    pub(in crate::platform::windows) fn win32(
        foreground: HWND,
        focus: HWND,
        process_id: u32,
    ) -> Self {
        Self {
            foreground,
            focus,
            process_id,
            uia_token: None,
            compatibility_epoch: None,
        }
    }

    pub(in crate::platform::windows) fn uia(
        foreground: HWND,
        focus: HWND,
        process_id: u32,
        token: super::super::browser_focus::ElementToken,
    ) -> Self {
        Self {
            foreground,
            focus,
            process_id,
            uia_token: Some(token),
            compatibility_epoch: None,
        }
    }

    pub(in crate::platform::windows) fn compatibility(
        foreground: HWND,
        focus: HWND,
        process_id: u32,
        epoch: u64,
    ) -> Self {
        Self::compatibility_with_uia_token(foreground, focus, process_id, epoch, None)
    }

    fn compatibility_with_uia_token(
        foreground: HWND,
        focus: HWND,
        process_id: u32,
        epoch: u64,
        uia_token: Option<super::super::browser_focus::ElementToken>,
    ) -> Self {
        Self {
            foreground,
            focus,
            process_id,
            uia_token,
            compatibility_epoch: Some(epoch),
        }
    }

    pub(in crate::platform::windows) fn compatibility_epoch(&self) -> Option<u64> {
        self.compatibility_epoch
    }

    pub(in crate::platform::windows) fn diagnostic_process_ids(
        &self,
    ) -> (Option<u32>, Option<u32>) {
        let focus_pid = if unsafe { GetForegroundWindow() } == self.foreground {
            process_id_for_window(self.focus)
        } else {
            None
        };
        ((self.process_id != 0).then_some(self.process_id), focus_pid)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct GuardedFocusIdentity {
    foreground: HWND,
    focus: HWND,
    process_id: u32,
    epoch: u64,
}

impl GuardedFocusIdentity {
    fn new(foreground: HWND, focus: HWND, process_id: u32, epoch: u64) -> Self {
        Self {
            foreground,
            focus,
            process_id,
            epoch,
        }
    }

    fn target(self, uia_token: Option<super::super::browser_focus::ElementToken>) -> FocusTarget {
        match uia_token {
            Some(token) => FocusTarget::compatibility_with_uia_token(
                self.foreground,
                self.focus,
                self.process_id,
                self.epoch,
                Some(token),
            ),
            None => {
                FocusTarget::compatibility(self.foreground, self.focus, self.process_id, self.epoch)
            }
        }
    }
}

#[derive(Clone, Debug)]
struct NativeFocusSnapshot {
    foreground: HWND,
    foreground_thread_id: u32,
    foreground_process_id: u32,
    focus: HWND,
    focused_thread_id: u32,
    focused_process_id: u32,
    class_name: String,
    style: u32,
    enabled: bool,
    belongs_to_foreground: bool,
}

impl NativeFocusSnapshot {
    fn guarded_identity(&self, epoch: u64) -> GuardedFocusIdentity {
        GuardedFocusIdentity::new(
            self.foreground,
            self.focus,
            self.foreground_process_id,
            epoch,
        )
    }

    fn identity_is_current(&self) -> bool {
        if unsafe { GetForegroundWindow() } != self.foreground {
            return false;
        }

        let mut foreground_process_id = 0u32;
        let foreground_thread_id =
            unsafe { GetWindowThreadProcessId(self.foreground, &mut foreground_process_id) };
        if foreground_thread_id != self.foreground_thread_id
            || foreground_process_id != self.foreground_process_id
        {
            return false;
        }

        let mut information: GUITHREADINFO = unsafe { zeroed() };
        information.cbSize = size_of::<GUITHREADINFO>() as u32;
        if unsafe { GetGUIThreadInfo(foreground_thread_id, &mut information) } == 0
            || information.hwndFocus != self.focus
        {
            return false;
        }

        let mut focused_process_id = 0u32;
        let focused_thread_id =
            unsafe { GetWindowThreadProcessId(self.focus, &mut focused_process_id) };
        focused_thread_id == self.focused_thread_id
            && focused_process_id == self.focused_process_id
            && self.belongs_to_foreground
            && (self.focus == self.foreground
                || unsafe { IsChild(self.foreground, self.focus) } != 0)
            && unsafe { GetForegroundWindow() } == self.foreground
    }

    fn compatibility_focus_is_current(&self, epoch: u64) -> bool {
        compatibility::is_current(epoch)
            && self.identity_is_current()
            && all_mouse_buttons_released()
            && compatibility::is_current(epoch)
            && self.identity_is_current()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AutomaticFocusRouteMemory {
    Fallback {
        identity: GuardedFocusIdentity,
        target_token: Option<super::super::browser_focus::ElementToken>,
        observed_token: Option<super::super::browser_focus::ElementToken>,
    },
    ConfirmedUia {
        identity: GuardedFocusIdentity,
        token: super::super::browser_focus::ElementToken,
    },
    Denied {
        identity: GuardedFocusIdentity,
        token: Option<super::super::browser_focus::ElementToken>,
    },
}

impl AutomaticFocusRouteMemory {
    fn identity(self) -> GuardedFocusIdentity {
        match self {
            Self::Fallback { identity, .. }
            | Self::ConfirmedUia { identity, .. }
            | Self::Denied { identity, .. } => identity,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct AutomaticFocusRouteState {
    memory: Option<AutomaticFocusRouteMemory>,
    generation: u64,
}

impl AutomaticFocusRouteState {
    fn begin_observation(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.generation = 1;
        }
        self.generation
    }

    fn retain_identity(&mut self, generation: u64, identity: Option<GuardedFocusIdentity>) -> bool {
        if generation != self.generation {
            return false;
        }
        if self.memory.map(AutomaticFocusRouteMemory::identity) != identity {
            self.memory = None;
        }
        true
    }

    fn clear_if_current(&mut self, generation: u64) {
        if generation == self.generation {
            self.memory = None;
        }
    }

    fn fallback_for_unknown(
        &mut self,
        identity: GuardedFocusIdentity,
        uia_token: Option<super::super::browser_focus::ElementToken>,
        generation: u64,
    ) -> Option<FocusTarget> {
        if generation != self.generation {
            return self.fallback_if_stale_is_consistent(identity, uia_token);
        }
        self.retain_identity(generation, Some(identity));

        match self.memory {
            Some(AutomaticFocusRouteMemory::Fallback {
                identity: _,
                target_token,
                observed_token,
            }) => {
                if observed_token.is_some() && uia_token.is_some() && observed_token != uia_token {
                    self.memory = Some(AutomaticFocusRouteMemory::Fallback {
                        identity,
                        target_token: uia_token,
                        observed_token: uia_token,
                    });
                    return Some(identity.target(uia_token));
                }

                if observed_token.is_none() && uia_token.is_some() {
                    self.memory = Some(AutomaticFocusRouteMemory::Fallback {
                        identity,
                        target_token,
                        observed_token: uia_token,
                    });
                }
                Some(identity.target(target_token))
            }
            Some(AutomaticFocusRouteMemory::ConfirmedUia { token, .. }) => {
                if uia_token.is_some_and(|current| current != token) {
                    self.memory = Some(AutomaticFocusRouteMemory::Fallback {
                        identity,
                        target_token: uia_token,
                        observed_token: uia_token,
                    });
                    Some(identity.target(uia_token))
                } else {
                    None
                }
            }
            Some(AutomaticFocusRouteMemory::Denied { token, .. }) => {
                if token.is_some() && uia_token.is_some() && token != uia_token {
                    self.memory = Some(AutomaticFocusRouteMemory::Fallback {
                        identity,
                        target_token: uia_token,
                        observed_token: uia_token,
                    });
                    Some(identity.target(uia_token))
                } else {
                    None
                }
            }
            None => {
                self.memory = Some(AutomaticFocusRouteMemory::Fallback {
                    identity,
                    target_token: uia_token,
                    observed_token: uia_token,
                });
                Some(identity.target(uia_token))
            }
        }
    }

    fn fallback_if_stale_is_consistent(
        &self,
        identity: GuardedFocusIdentity,
        uia_token: Option<super::super::browser_focus::ElementToken>,
    ) -> Option<FocusTarget> {
        match self.memory {
            Some(AutomaticFocusRouteMemory::Fallback {
                identity: route_identity,
                target_token,
                observed_token,
            }) if route_identity == identity
                && uia_token.is_none_or(|token| observed_token == Some(token)) =>
            {
                Some(identity.target(target_token))
            }
            _ => None,
        }
    }

    fn verified_uia_target(
        &mut self,
        identity: GuardedFocusIdentity,
        strict_target: FocusTarget,
        token: super::super::browser_focus::ElementToken,
        generation: u64,
    ) -> Option<FocusTarget> {
        if generation != self.generation {
            return match self.memory {
                Some(AutomaticFocusRouteMemory::Fallback {
                    identity: route_identity,
                    target_token,
                    observed_token: Some(observed_token),
                }) if route_identity == identity && observed_token == token => {
                    Some(identity.target(target_token))
                }
                Some(AutomaticFocusRouteMemory::ConfirmedUia {
                    identity: route_identity,
                    token: route_token,
                }) if route_identity == identity && route_token == token => Some(strict_target),
                _ => None,
            };
        }
        self.retain_identity(generation, Some(identity));
        match self.memory {
            Some(AutomaticFocusRouteMemory::Fallback {
                target_token,
                observed_token,
                ..
            }) if observed_token.is_none_or(|observed| observed == token) => {
                self.memory = Some(AutomaticFocusRouteMemory::Fallback {
                    identity,
                    target_token,
                    observed_token: Some(token),
                });
                Some(identity.target(target_token))
            }
            _ => {
                self.memory = Some(AutomaticFocusRouteMemory::ConfirmedUia { identity, token });
                Some(strict_target)
            }
        }
    }

    fn deny(
        &mut self,
        identity: GuardedFocusIdentity,
        token: Option<super::super::browser_focus::ElementToken>,
        generation: u64,
    ) {
        if !self.retain_identity(generation, Some(identity)) {
            return;
        }
        self.memory = Some(AutomaticFocusRouteMemory::Denied { identity, token });
    }
}

static AUTOMATIC_FOCUS_ROUTE_STATE: Mutex<AutomaticFocusRouteState> =
    Mutex::new(AutomaticFocusRouteState {
        memory: None,
        generation: 0,
    });

fn with_automatic_focus_route_state<T>(
    update: impl FnOnce(&mut AutomaticFocusRouteState) -> T,
) -> T {
    let mut state = AUTOMATIC_FOCUS_ROUTE_STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    update(&mut state)
}

fn begin_automatic_focus_route_observation() -> u64 {
    with_automatic_focus_route_state(AutomaticFocusRouteState::begin_observation)
}

fn retain_automatic_focus_route_identity(generation: u64, identity: Option<GuardedFocusIdentity>) {
    with_automatic_focus_route_state(|state| state.retain_identity(generation, identity));
}

fn clear_automatic_focus_route_state(generation: u64) {
    with_automatic_focus_route_state(|state| state.clear_if_current(generation));
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::platform::windows) enum FocusObservation {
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

    pub(in crate::platform::windows) fn editable_target(self) -> Option<FocusTarget> {
        match self {
            Self::Editable(target) => Some(target),
            Self::Ineligible(_)
            | Self::Unavailable { .. }
            | Self::Timeout { .. }
            | Self::NoTarget { .. } => None,
        }
    }

    pub(in crate::platform::windows) fn diagnostic_process_ids(self) -> (Option<u32>, Option<u32>) {
        diagnostic_process_ids_with(
            self,
            process_id_for_window,
            diagnostic_process_ids_for_foreground,
        )
    }
}

fn process_id_for_window(window: HWND) -> Option<u32> {
    if window == 0 {
        return None;
    }
    let mut process_id = 0;
    unsafe { GetWindowThreadProcessId(window, &mut process_id) };
    (process_id != 0).then_some(process_id)
}

pub(in crate::platform::windows) fn diagnostic_process_ids_for_foreground(
    foreground: HWND,
) -> (Option<u32>, Option<u32>) {
    if foreground == 0 {
        return (None, None);
    }

    let mut foreground_process_id = 0;
    let foreground_thread_id =
        unsafe { GetWindowThreadProcessId(foreground, &mut foreground_process_id) };
    let foreground_pid = (foreground_process_id != 0).then_some(foreground_process_id);
    if foreground_thread_id == 0 || foreground_pid.is_none() {
        return (foreground_pid, None);
    }
    if unsafe { GetForegroundWindow() } != foreground {
        return (foreground_pid, None);
    }

    let mut information: GUITHREADINFO = unsafe { zeroed() };
    information.cbSize = size_of::<GUITHREADINFO>() as u32;
    if unsafe { GetGUIThreadInfo(foreground_thread_id, &mut information) } == 0
        || information.hwndFocus == 0
        || unsafe { GetForegroundWindow() } != foreground
    {
        return (foreground_pid, None);
    }

    (foreground_pid, process_id_for_window(information.hwndFocus))
}

fn diagnostic_process_ids_with(
    observation: FocusObservation,
    mut process_id_for_window: impl FnMut(HWND) -> Option<u32>,
    mut focus_pids_for_foreground: impl FnMut(HWND) -> (Option<u32>, Option<u32>),
) -> (Option<u32>, Option<u32>) {
    match observation {
        FocusObservation::Editable(target) | FocusObservation::Ineligible(target) => (
            (target.process_id != 0).then_some(target.process_id),
            process_id_for_window(target.focus),
        ),
        FocusObservation::Unavailable { foreground } | FocusObservation::Timeout { foreground } => {
            focus_pids_for_foreground(foreground)
        }
        FocusObservation::NoTarget {
            foreground: Some(foreground),
        } => focus_pids_for_foreground(foreground),
        FocusObservation::NoTarget { foreground: None } => (None, None),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BlockedFocus {
    Target(FocusTarget),
    Foreground { hwnd: HWND, event_time: u32 },
}

#[derive(Default)]
pub(in crate::platform::windows) struct FocusPassThroughGuard {
    blocked: Option<BlockedFocus>,
}

impl FocusPassThroughGuard {
    pub(in crate::platform::windows) fn must_pass_through(
        &mut self,
        observation: FocusObservation,
    ) -> bool {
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

    pub(in crate::platform::windows) fn block_after_passthrough(
        &mut self,
        observation: FocusObservation,
        event_time: u32,
    ) -> bool {
        let blocked = match observation {
            FocusObservation::Editable(target) | FocusObservation::Ineligible(target) => {
                Some(BlockedFocus::Target(target))
            }
            FocusObservation::Unavailable { foreground }
            | FocusObservation::Timeout { foreground } => Some(BlockedFocus::Foreground {
                hwnd: foreground,
                event_time,
            }),
            FocusObservation::NoTarget {
                foreground: Some(foreground),
            } => Some(BlockedFocus::Foreground {
                hwnd: foreground,
                event_time,
            }),
            FocusObservation::NoTarget { foreground: None } => None,
        };
        let changed = match (self.blocked, blocked) {
            (
                Some(BlockedFocus::Foreground { hwnd: previous, .. }),
                Some(BlockedFocus::Foreground { hwnd: next, .. }),
            ) => previous != next,
            (previous, next) => previous != next,
        };
        self.blocked = blocked;
        changed
    }

    pub(in crate::platform::windows) fn recover_after_focus_event(
        &mut self,
        source_foreground: HWND,
        event_time: u32,
    ) -> bool {
        let Some(BlockedFocus::Foreground {
            hwnd,
            event_time: blocked_event_time,
        }) = self.blocked
        else {
            return false;
        };
        if hwnd != source_foreground || !event_time_is_after(event_time, blocked_event_time) {
            return false;
        }
        self.blocked = None;
        true
    }

    pub(in crate::platform::windows) fn reset(&mut self) {
        self.blocked = None;
    }
}

fn event_time_is_after(candidate: u32, previous: u32) -> bool {
    let elapsed = candidate.wrapping_sub(previous);
    elapsed != 0 && elapsed < (1 << 31)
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
        BlockedFocus::Foreground { hwnd: previous, .. } => current
            .foreground()
            .map_or(true, |foreground| foreground == previous),
    }
}

pub(in crate::platform::windows) fn focus_observation_matches(
    observation: FocusObservation,
    expected: Option<FocusTarget>,
) -> bool {
    observation.editable_target() == expected
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Win32EditRoute {
    Editable,
    Ineligible,
    Scintilla,
    UseUia,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FocusProcessRoute {
    SameProcess,
    UseUia,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum GuardedFallbackRoute {
    Eligible,
    Ineligible,
    Unavailable,
}

fn classify_focus_process_route(
    foreground_process_id: u32,
    focused_process_id: u32,
    focused_is_child: bool,
) -> FocusProcessRoute {
    if foreground_process_id == 0 || focused_process_id == 0 {
        FocusProcessRoute::Unavailable
    } else if foreground_process_id == focused_process_id {
        FocusProcessRoute::SameProcess
    } else if focused_is_child {
        FocusProcessRoute::UseUia
    } else {
        FocusProcessRoute::Unavailable
    }
}

fn classify_win32_edit_route(class_name: Option<&str>, style: Option<u32>) -> Win32EditRoute {
    let Some(class_name) = class_name else {
        return Win32EditRoute::Unavailable;
    };
    if class_name == "Scintilla" {
        return Win32EditRoute::Scintilla;
    }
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

fn classify_guarded_fallback_native_route(
    foreground_process_id: u32,
    focused_process_id: u32,
    belongs_to_foreground: bool,
    class_name: Option<&str>,
    style: Option<u32>,
    enabled: Option<bool>,
) -> GuardedFallbackRoute {
    if foreground_process_id == 0 || focused_process_id == 0 || !belongs_to_foreground {
        return GuardedFallbackRoute::Unavailable;
    }
    let Some(enabled) = enabled else {
        return GuardedFallbackRoute::Unavailable;
    };
    if !enabled {
        return GuardedFallbackRoute::Ineligible;
    }
    let Some(class_name) = class_name else {
        return GuardedFallbackRoute::Unavailable;
    };

    match classify_win32_edit_route(Some(class_name), style) {
        Win32EditRoute::Editable | Win32EditRoute::Ineligible | Win32EditRoute::Scintilla => {
            GuardedFallbackRoute::Ineligible
        }
        Win32EditRoute::Unavailable => GuardedFallbackRoute::Unavailable,
        Win32EditRoute::UseUia if is_known_native_control_without_fallback(class_name) => {
            GuardedFallbackRoute::Ineligible
        }
        Win32EditRoute::UseUia => GuardedFallbackRoute::Eligible,
    }
}

fn is_known_noneditable_native_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "Button"
            | "Static"
            | "ComboLBox"
            | "ListBox"
            | "ListView"
            | "SysListView32"
            | "SysTreeView32"
            | "TreeView20WndClass"
            | "SysTabControl32"
            | "SysHeader32"
            | "ToolbarWindow32"
            | "ReBarWindow32"
            | "msctls_statusbar32"
            | "msctls_trackbar32"
            | "msctls_updown32"
            | "ScrollBar"
    )
}

fn is_known_native_control_without_fallback(class_name: &str) -> bool {
    class_name == "ComboBox" || is_known_noneditable_native_class(class_name)
}

fn native_focus_is_protected(class_name: &str, style: u32, enabled: bool) -> bool {
    !enabled
        || matches!(
            classify_win32_edit_route(Some(class_name), Some(style)),
            Win32EditRoute::Ineligible
        )
        || is_known_noneditable_native_class(class_name)
}

const MOUSE_BUTTONS: [i32; 5] = [
    VK_LBUTTON as i32,
    VK_RBUTTON as i32,
    VK_MBUTTON as i32,
    VK_XBUTTON1 as i32,
    VK_XBUTTON2 as i32,
];

fn all_mouse_buttons_released_with(mut is_down: impl FnMut(i32) -> bool) -> bool {
    MOUSE_BUTTONS.into_iter().all(|button| !is_down(button))
}

fn all_mouse_buttons_released() -> bool {
    all_mouse_buttons_released_with(|button| unsafe { GetAsyncKeyState(button) < 0 })
}

fn guarded_fallback_observation(
    snapshot: &NativeFocusSnapshot,
    epoch: u64,
    uia_token: Option<browser_focus::ElementToken>,
    generation: u64,
) -> FocusObservation {
    if !snapshot.compatibility_focus_is_current(epoch) {
        clear_automatic_focus_route_state(generation);
        return FocusObservation::Unavailable {
            foreground: snapshot.foreground,
        };
    }

    let identity = snapshot.guarded_identity(epoch);
    let target = with_automatic_focus_route_state(|state| {
        state.fallback_for_unknown(identity, uia_token, generation)
    });
    let Some(target) = target else {
        return FocusObservation::Unavailable {
            foreground: snapshot.foreground,
        };
    };

    if !snapshot.compatibility_focus_is_current(epoch) {
        clear_automatic_focus_route_state(generation);
        return FocusObservation::Unavailable {
            foreground: snapshot.foreground,
        };
    }

    FocusObservation::Editable(target)
}

fn observe_verified_uia_target(
    snapshot: &NativeFocusSnapshot,
    epoch: Option<u64>,
    target: FocusTarget,
    token: browser_focus::ElementToken,
    generation: u64,
) -> Option<FocusTarget> {
    let Some(epoch) = epoch else {
        clear_automatic_focus_route_state(generation);
        return Some(target);
    };

    if !snapshot.compatibility_focus_is_current(epoch) {
        clear_automatic_focus_route_state(generation);
        return None;
    }

    let identity = snapshot.guarded_identity(epoch);
    with_automatic_focus_route_state(|state| {
        state.verified_uia_target(identity, target, token, generation)
    })
}

fn remember_uia_denial(
    snapshot: &NativeFocusSnapshot,
    epoch: Option<u64>,
    token: Option<browser_focus::ElementToken>,
    generation: u64,
) {
    let Some(epoch) = epoch else {
        clear_automatic_focus_route_state(generation);
        return;
    };

    let identity = snapshot.guarded_identity(epoch);
    with_automatic_focus_route_state(|state| state.deny(identity, token, generation));
}

fn automatic_fallback_or_pass_through(
    snapshot: &NativeFocusSnapshot,
    epoch: Option<u64>,
    uia_token: Option<browser_focus::ElementToken>,
    unavailable_observation: FocusObservation,
    generation: u64,
) -> FocusObservation {
    let Some(epoch) = epoch else {
        clear_automatic_focus_route_state(generation);
        return unavailable_observation;
    };

    match classify_guarded_fallback_native_route(
        snapshot.foreground_process_id,
        snapshot.focused_process_id,
        snapshot.belongs_to_foreground,
        Some(&snapshot.class_name),
        Some(snapshot.style),
        Some(snapshot.enabled),
    ) {
        GuardedFallbackRoute::Eligible => {
            guarded_fallback_observation(snapshot, epoch, uia_token, generation)
        }
        GuardedFallbackRoute::Ineligible => {
            remember_uia_denial(snapshot, Some(epoch), uia_token, generation);
            FocusObservation::Ineligible(FocusTarget::win32(
                snapshot.foreground,
                snapshot.focus,
                snapshot.foreground_process_id,
            ))
        }
        GuardedFallbackRoute::Unavailable => {
            clear_automatic_focus_route_state(generation);
            unavailable_observation
        }
    }
}

fn classify_scintilla_read_only(read_only: Option<usize>) -> Win32EditRoute {
    match read_only {
        Some(0) => Win32EditRoute::Editable,
        Some(_) => Win32EditRoute::Ineligible,
        None => Win32EditRoute::Unavailable,
    }
}

pub(super) fn classify_registered_editor_focus(
    foreground: HWND,
    focused: HWND,
    process_id: u32,
    focused_process_id: u32,
    registered_pair: Option<(HWND, HWND)>,
    focused_is_child: bool,
    class_name: Option<&str>,
    style: Option<u32>,
    enabled: Option<bool>,
) -> Option<FocusObservation> {
    let (owner, candidate) = registered_pair?;
    if owner == 0 || candidate == 0 || foreground != owner {
        return None;
    }
    if focused == 0 || process_id == 0 || focused_process_id == 0 {
        return Some(FocusObservation::Unavailable { foreground });
    }
    if focused_process_id != process_id {
        return Some(FocusObservation::NoTarget {
            foreground: Some(foreground),
        });
    }

    if focused == candidate {
        let route = match class_name {
            Some("Edit") => match (style, enabled) {
                (Some(style), Some(true)) if is_supported_edit_style(style) => {
                    Win32EditRoute::Editable
                }
                (Some(_), Some(_)) => Win32EditRoute::Ineligible,
                _ => Win32EditRoute::Unavailable,
            },
            Some(_) => Win32EditRoute::Ineligible,
            None => Win32EditRoute::Unavailable,
        };
        return Some(match route {
            Win32EditRoute::Editable => {
                FocusObservation::Editable(FocusTarget::win32(foreground, focused, process_id))
            }
            Win32EditRoute::Ineligible => {
                FocusObservation::Ineligible(FocusTarget::win32(foreground, focused, process_id))
            }
            Win32EditRoute::Unavailable | Win32EditRoute::Scintilla | Win32EditRoute::UseUia => {
                FocusObservation::Unavailable { foreground }
            }
        });
    }

    if focused == owner || focused_is_child {
        Some(FocusObservation::Ineligible(FocusTarget::win32(
            foreground, focused, process_id,
        )))
    } else {
        Some(FocusObservation::NoTarget {
            foreground: Some(foreground),
        })
    }
}

const SCI_GETREADONLY: u32 = 2140;
const SCINTILLA_PROBE_TIMEOUT_MS: u32 = 10;

static UIA_READY: AtomicBool = AtomicBool::new(false);

pub(in crate::platform::windows) fn set_uia_ready(ready: bool) {
    UIA_READY.store(ready, Ordering::Release);
}

pub(in crate::platform::windows) fn current_focus_target() -> Option<FocusTarget> {
    current_focus_observation().editable_target()
}

pub(in crate::platform::windows) fn current_focus_observation() -> FocusObservation {
    unsafe {
        let route_generation = begin_automatic_focus_route_observation();
        let compatibility_epoch = compatibility::capture_epoch();
        let foreground = GetForegroundWindow();
        if foreground == 0 {
            clear_automatic_focus_route_state(route_generation);
            return FocusObservation::NoTarget { foreground: None };
        }
        let mut process_id = 0u32;
        let thread_id = GetWindowThreadProcessId(foreground, &mut process_id);
        if thread_id == 0 || process_id == 0 {
            clear_automatic_focus_route_state(route_generation);
            return FocusObservation::Unavailable { foreground };
        }
        if process_id == GetCurrentProcessId() {
            clear_automatic_focus_route_state(route_generation);
            let Some(permit) = own_edit::current_editor_for_owner(foreground) else {
                return FocusObservation::NoTarget {
                    foreground: Some(foreground),
                };
            };
            if thread_id != permit.thread_id
                || !own_edit::is_current_permit(permit)
                || !own_edit::editor_windows_are_current(permit)
            {
                return FocusObservation::Unavailable { foreground };
            }

            let mut information: GUITHREADINFO = zeroed();
            information.cbSize = size_of::<GUITHREADINFO>() as u32;
            if GetGUIThreadInfo(thread_id, &mut information) == 0 || information.hwndFocus == 0 {
                return FocusObservation::Unavailable { foreground };
            }

            let focused = information.hwndFocus;
            let mut focused_process_id = 0u32;
            GetWindowThreadProcessId(focused, &mut focused_process_id);
            let focused_is_child = focused == foreground || IsChild(foreground, focused) != 0;
            let (class_name, style, enabled) = if focused == permit.candidate {
                let mut class_name_buffer = [0u16; 64];
                let count = GetClassNameW(
                    focused,
                    class_name_buffer.as_mut_ptr(),
                    class_name_buffer.len() as i32,
                );
                if count <= 0 {
                    (None, None, None)
                } else {
                    (
                        Some(String::from_utf16_lossy(
                            &class_name_buffer[..count as usize],
                        )),
                        Some(GetWindowLongW(focused, GWL_STYLE) as u32),
                        Some(IsWindowEnabled(focused) != 0),
                    )
                }
            } else {
                (None, None, None)
            };
            let observation = classify_registered_editor_focus(
                foreground,
                focused,
                process_id,
                focused_process_id,
                Some((permit.owner, permit.candidate)),
                focused_is_child,
                class_name.as_deref(),
                style,
                enabled,
            )
            .unwrap_or(FocusObservation::NoTarget {
                foreground: Some(foreground),
            });

            if !own_edit::is_current_permit(permit) || !own_edit::editor_windows_are_current(permit)
            {
                return FocusObservation::Unavailable { foreground };
            }
            let current_foreground = GetForegroundWindow();
            if current_foreground != foreground {
                return FocusObservation::NoTarget {
                    foreground: (current_foreground != 0).then_some(current_foreground),
                };
            }
            return observation;
        }

        let mut information: GUITHREADINFO = zeroed();
        information.cbSize = size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(thread_id, &mut information) == 0 || information.hwndFocus == 0 {
            clear_automatic_focus_route_state(route_generation);
            return FocusObservation::Unavailable { foreground };
        }

        let focus = information.hwndFocus;
        let mut focused_process_id = 0u32;
        let focused_thread_id = GetWindowThreadProcessId(focus, &mut focused_process_id);
        if focused_thread_id == 0 || focused_process_id == 0 {
            clear_automatic_focus_route_state(route_generation);
            return FocusObservation::Unavailable { foreground };
        }
        let belongs_to_foreground = focus == foreground || IsChild(foreground, focus) != 0;
        let focused_is_child = focused_process_id != process_id && belongs_to_foreground;
        let process_route =
            classify_focus_process_route(process_id, focused_process_id, focused_is_child);
        if !belongs_to_foreground || process_route == FocusProcessRoute::Unavailable {
            clear_automatic_focus_route_state(route_generation);
            return FocusObservation::Unavailable { foreground };
        }

        let mut class_name_buffer = [0u16; 64];
        let count = GetClassNameW(
            focus,
            class_name_buffer.as_mut_ptr(),
            class_name_buffer.len() as i32,
        );
        if count <= 0 {
            clear_automatic_focus_route_state(route_generation);
            return FocusObservation::Unavailable { foreground };
        }
        let class_name = String::from_utf16_lossy(&class_name_buffer[..count as usize]);
        let style = GetWindowLongW(focus, GWL_STYLE) as u32;
        let enabled = IsWindowEnabled(focus) != 0;
        let snapshot = NativeFocusSnapshot {
            foreground,
            foreground_thread_id: thread_id,
            foreground_process_id: process_id,
            focus,
            focused_thread_id,
            focused_process_id,
            class_name,
            style,
            enabled,
            belongs_to_foreground,
        };
        let guarded_identity = compatibility_epoch.map(|epoch| snapshot.guarded_identity(epoch));
        retain_automatic_focus_route_identity(route_generation, guarded_identity);

        if native_focus_is_protected(&snapshot.class_name, snapshot.style, snapshot.enabled) {
            remember_uia_denial(&snapshot, compatibility_epoch, None, route_generation);
            return FocusObservation::Ineligible(FocusTarget::win32(
                snapshot.foreground,
                snapshot.focus,
                snapshot.foreground_process_id,
            ));
        }

        let route = classify_win32_edit_route(Some(&snapshot.class_name), Some(snapshot.style));

        match route {
            Win32EditRoute::Editable => {
                clear_automatic_focus_route_state(route_generation);
                FocusObservation::Editable(FocusTarget::win32(
                    snapshot.foreground,
                    snapshot.focus,
                    snapshot.foreground_process_id,
                ))
            }
            Win32EditRoute::Ineligible => {
                remember_uia_denial(&snapshot, compatibility_epoch, None, route_generation);
                FocusObservation::Ineligible(FocusTarget::win32(
                    snapshot.foreground,
                    snapshot.focus,
                    snapshot.foreground_process_id,
                ))
            }
            Win32EditRoute::Scintilla => {
                let mut read_only = 0usize;
                let result = SendMessageTimeoutW(
                    snapshot.focus,
                    SCI_GETREADONLY,
                    0,
                    0,
                    SMTO_ABORTIFHUNG,
                    SCINTILLA_PROBE_TIMEOUT_MS,
                    &mut read_only,
                );
                if result == 0 || !snapshot.identity_is_current() {
                    clear_automatic_focus_route_state(route_generation);
                    return FocusObservation::Unavailable { foreground };
                }

                match classify_scintilla_read_only(Some(read_only)) {
                    Win32EditRoute::Editable => {
                        clear_automatic_focus_route_state(route_generation);
                        FocusObservation::Editable(FocusTarget::win32(
                            snapshot.foreground,
                            snapshot.focus,
                            snapshot.foreground_process_id,
                        ))
                    }
                    Win32EditRoute::Ineligible => {
                        remember_uia_denial(&snapshot, compatibility_epoch, None, route_generation);
                        FocusObservation::Ineligible(FocusTarget::win32(
                            snapshot.foreground,
                            snapshot.focus,
                            snapshot.foreground_process_id,
                        ))
                    }
                    Win32EditRoute::Scintilla
                    | Win32EditRoute::UseUia
                    | Win32EditRoute::Unavailable => FocusObservation::Unavailable { foreground },
                }
            }
            Win32EditRoute::Unavailable => {
                clear_automatic_focus_route_state(route_generation);
                FocusObservation::Unavailable { foreground }
            }
            Win32EditRoute::UseUia => {
                if !UIA_READY.load(Ordering::Acquire) {
                    return automatic_fallback_or_pass_through(
                        &snapshot,
                        compatibility_epoch,
                        None,
                        FocusObservation::Unavailable { foreground },
                        route_generation,
                    );
                }

                let probe = browser_focus::probe_foreground_edit(foreground);
                if !snapshot.identity_is_current() {
                    clear_automatic_focus_route_state(route_generation);
                    return FocusObservation::Unavailable { foreground };
                }

                match probe {
                    ProbeResult::Editable(token) => {
                        let target = FocusTarget::uia(
                            snapshot.foreground,
                            snapshot.focus,
                            snapshot.foreground_process_id,
                            token,
                        );
                        match observe_verified_uia_target(
                            &snapshot,
                            compatibility_epoch,
                            target,
                            token,
                            route_generation,
                        ) {
                            Some(target) => FocusObservation::Editable(target),
                            None => FocusObservation::Unavailable { foreground },
                        }
                    }
                    ProbeResult::Ineligible(token) => {
                        remember_uia_denial(
                            &snapshot,
                            compatibility_epoch,
                            Some(token),
                            route_generation,
                        );
                        FocusObservation::Ineligible(FocusTarget::uia(
                            snapshot.foreground,
                            snapshot.focus,
                            snapshot.foreground_process_id,
                            token,
                        ))
                    }
                    ProbeResult::Unknown(token) => automatic_fallback_or_pass_through(
                        &snapshot,
                        compatibility_epoch,
                        Some(token),
                        FocusObservation::Unavailable { foreground },
                        route_generation,
                    ),
                    ProbeResult::Unavailable => automatic_fallback_or_pass_through(
                        &snapshot,
                        compatibility_epoch,
                        None,
                        FocusObservation::Unavailable { foreground },
                        route_generation,
                    ),
                    ProbeResult::Timeout => automatic_fallback_or_pass_through(
                        &snapshot,
                        compatibility_epoch,
                        None,
                        FocusObservation::Timeout { foreground },
                        route_generation,
                    ),
                }
            }
        }
    }
}

fn is_supported_edit_style(style: u32) -> bool {
    style != 0 && style & (0x20 | 0x0800) == 0
}

#[cfg(test)]
mod tests;
