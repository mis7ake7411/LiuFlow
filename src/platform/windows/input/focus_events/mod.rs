use std::sync::atomic::{AtomicIsize, Ordering};

use windows_sys::Win32::{
    Foundation::{GetLastError, HWND},
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
        WindowsAndMessaging::{
            EVENT_OBJECT_FOCUS, EVENT_SYSTEM_FOREGROUND, GetForegroundWindow, IsChild,
            PostMessageW, WINEVENT_OUTOFCONTEXT,
        },
    },
};

use crate::platform::windows::input::compatibility;
use crate::platform::windows::runtime::{WM_FOCUS_CHANGED, WM_FOREGROUND_CHANGED};

static MAIN_WINDOW: AtomicIsize = AtomicIsize::new(0);

#[derive(Default)]
pub(in crate::platform::windows) struct FocusEventHook {
    object_focus: HWINEVENTHOOK,
    system_foreground: HWINEVENTHOOK,
}

impl FocusEventHook {
    pub(in crate::platform::windows) fn is_installed(&self) -> bool {
        self.object_focus != 0 && self.system_foreground != 0
    }
}

pub(in crate::platform::windows) fn install(main_window: HWND) -> Result<FocusEventHook, u32> {
    install_with(
        main_window,
        |event_min, event_max, flags| {
            let hook = unsafe {
                SetWinEventHook(
                    event_min,
                    event_max,
                    0,
                    Some(focus_event_callback),
                    0,
                    0,
                    flags,
                )
            };
            if hook == 0 {
                Err(unsafe { GetLastError() })
            } else {
                Ok(hook)
            }
        },
        |hook| unsafe { UnhookWinEvent(hook) != 0 },
    )
}

fn install_with(
    main_window: HWND,
    mut install_hook: impl FnMut(u32, u32, u32) -> Result<HWINEVENTHOOK, u32>,
    mut unhook: impl FnMut(HWINEVENTHOOK) -> bool,
) -> Result<FocusEventHook, u32> {
    MAIN_WINDOW.store(main_window, Ordering::Release);
    let flags = WINEVENT_OUTOFCONTEXT;
    let object_focus = match install_hook(EVENT_OBJECT_FOCUS, EVENT_OBJECT_FOCUS, flags) {
        Ok(hook) => hook,
        Err(error) => {
            MAIN_WINDOW.store(0, Ordering::Release);
            return Err(error);
        }
    };
    let system_foreground =
        match install_hook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, flags) {
            Ok(hook) => hook,
            Err(error) => {
                let _ = unhook(object_focus);
                MAIN_WINDOW.store(0, Ordering::Release);
                return Err(error);
            }
        };
    Ok(FocusEventHook {
        object_focus,
        system_foreground,
    })
}

pub(in crate::platform::windows) fn uninstall(hook: FocusEventHook) -> bool {
    uninstall_with(hook, |hook| unsafe { UnhookWinEvent(hook) != 0 })
}

fn uninstall_with(hook: FocusEventHook, mut unhook: impl FnMut(HWINEVENTHOOK) -> bool) -> bool {
    let object_unhooked = hook.object_focus != 0 && unhook(hook.object_focus);
    let foreground_unhooked = hook.system_foreground != 0 && unhook(hook.system_foreground);
    MAIN_WINDOW.store(0, Ordering::Release);
    object_unhooked && foreground_unhooked
}

unsafe extern "system" fn focus_event_callback(
    _hook: HWINEVENTHOOK,
    event: u32,
    source_window: HWND,
    _object_id: i32,
    _child_id: i32,
    _event_thread_id: u32,
    event_time: u32,
) {
    let foreground = unsafe { GetForegroundWindow() };
    let is_child = foreground != 0
        && source_window != foreground
        && unsafe { IsChild(foreground, source_window) != 0 };
    if !event_source_is_relevant(foreground, source_window, is_child) {
        return;
    }

    let main_window = MAIN_WINDOW.load(Ordering::Acquire);
    if main_window == 0 {
        return;
    }
    compatibility::record_activity();
    unsafe {
        PostMessageW(
            main_window,
            focus_event_message(event),
            event_time as usize,
            foreground,
        );
    }
}

fn focus_event_message(event: u32) -> u32 {
    if event == EVENT_SYSTEM_FOREGROUND {
        WM_FOREGROUND_CHANGED
    } else {
        WM_FOCUS_CHANGED
    }
}

fn event_source_is_relevant(foreground: HWND, source: HWND, is_child: bool) -> bool {
    foreground != 0 && source != 0 && (source == foreground || is_child)
}

#[cfg(test)]
mod tests;
