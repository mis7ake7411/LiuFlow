use std::{
    mem::{size_of, zeroed},
    sync::atomic::{AtomicBool, Ordering},
};

use windows_sys::Win32::{
    Foundation::HWND,
    System::Threading::GetCurrentProcessId,
    UI::Input::KeyboardAndMouse::IsWindowEnabled,
    UI::WindowsAndMessaging::{
        GUITHREADINFO, GWL_STYLE, GetClassNameW, GetForegroundWindow, GetGUIThreadInfo,
        GetWindowLongW, GetWindowThreadProcessId, IsChild, SMTO_ABORTIFHUNG, SendMessageTimeoutW,
    },
};

use super::super::browser_focus::{self, ProbeResult};
use super::own_edit;

#[derive(Clone, Copy, Debug)]
pub(in crate::platform::windows) struct FocusTarget {
    pub(in crate::platform::windows) foreground: HWND,
    pub(in crate::platform::windows) focus: HWND,
    pub(in crate::platform::windows) process_id: u32,
    pub(in crate::platform::windows) uia_token: Option<super::super::browser_focus::ElementToken>,
}

impl PartialEq for FocusTarget {
    fn eq(&self, other: &Self) -> bool {
        if self.foreground != other.foreground || self.process_id != other.process_id {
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
        }
    }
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
            return FocusObservation::Unavailable { foreground };
        }

        let mut focused_process_id = 0u32;
        GetWindowThreadProcessId(information.hwndFocus, &mut focused_process_id);
        let focused_is_child = focused_process_id != 0
            && focused_process_id != process_id
            && IsChild(foreground, information.hwndFocus) != 0;
        let route =
            match classify_focus_process_route(process_id, focused_process_id, focused_is_child) {
                FocusProcessRoute::SameProcess => {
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
                    classify_win32_edit_route(
                        Some(&class_name),
                        Some(GetWindowLongW(information.hwndFocus, GWL_STYLE) as u32),
                    )
                }
                FocusProcessRoute::UseUia => Win32EditRoute::UseUia,
                FocusProcessRoute::Unavailable => {
                    return FocusObservation::Unavailable { foreground };
                }
            };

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
            Win32EditRoute::Scintilla => {
                let mut read_only = 0usize;
                let result = SendMessageTimeoutW(
                    information.hwndFocus,
                    SCI_GETREADONLY,
                    0,
                    0,
                    SMTO_ABORTIFHUNG,
                    SCINTILLA_PROBE_TIMEOUT_MS,
                    &mut read_only,
                );
                if result == 0 {
                    return FocusObservation::Unavailable { foreground };
                }

                match classify_scintilla_read_only(Some(read_only)) {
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
                    Win32EditRoute::Scintilla
                    | Win32EditRoute::UseUia
                    | Win32EditRoute::Unavailable => FocusObservation::Unavailable { foreground },
                }
            }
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

#[cfg(test)]
mod tests;
