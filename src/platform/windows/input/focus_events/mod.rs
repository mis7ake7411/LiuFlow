use std::sync::atomic::{AtomicIsize, Ordering};

use windows_sys::Win32::{
    Foundation::{GetLastError, HWND},
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
        WindowsAndMessaging::{
            EVENT_OBJECT_FOCUS, GetForegroundWindow, IsChild, PostMessageW, WINEVENT_OUTOFCONTEXT,
            WINEVENT_SKIPOWNPROCESS,
        },
    },
};

use crate::platform::windows::runtime::WM_FOCUS_CHANGED;

static MAIN_WINDOW: AtomicIsize = AtomicIsize::new(0);

pub(in crate::platform::windows) type FocusEventHook = HWINEVENTHOOK;

pub(in crate::platform::windows) fn install(main_window: HWND) -> Result<FocusEventHook, u32> {
    MAIN_WINDOW.store(main_window, Ordering::Release);
    let hook = unsafe {
        SetWinEventHook(
            EVENT_OBJECT_FOCUS,
            EVENT_OBJECT_FOCUS,
            0,
            Some(focus_event_callback),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    };
    if hook == 0 {
        MAIN_WINDOW.store(0, Ordering::Release);
        Err(unsafe { GetLastError() })
    } else {
        Ok(hook)
    }
}

pub(in crate::platform::windows) fn uninstall(hook: FocusEventHook) -> bool {
    let unhooked = hook != 0 && unsafe { UnhookWinEvent(hook) != 0 };
    MAIN_WINDOW.store(0, Ordering::Release);
    unhooked
}

unsafe extern "system" fn focus_event_callback(
    _hook: HWINEVENTHOOK,
    _event: u32,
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
    unsafe {
        PostMessageW(
            main_window,
            WM_FOCUS_CHANGED,
            event_time as usize,
            foreground,
        );
    }
}

fn event_source_is_relevant(foreground: HWND, source: HWND, is_child: bool) -> bool {
    foreground != 0 && source != 0 && (source == foreground || is_child)
}

#[cfg(test)]
mod tests;
