use super::super::send_text::worker::Worker;
use super::{RUNTIME, send_queue::submit_pending};
use std::ptr::null;
use windows_sys::Win32::{
    Foundation::{HWND, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT},
    UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, IsChild, IsDialogMessageW, MSG, MWMO_INPUTAVAILABLE,
        MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, QS_ALLINPUT, TranslateMessage,
        WM_KEYFIRST, WM_KEYLAST, WM_QUIT,
    },
};

pub(super) fn run(main_window: HWND) {
    let mut message: MSG = unsafe { std::mem::zeroed() };
    let mut use_event = true;
    loop {
        let (busy, handle) = RUNTIME.with_borrow(|slot| {
            slot.as_ref()
                .map(|runtime| {
                    (
                        runtime.send_queue.is_active(),
                        runtime
                            .send_queue
                            .worker
                            .as_ref()
                            .and_then(Worker::wait_handle),
                    )
                })
                .unwrap_or_default()
        });
        if busy {
            // The event gives immediate completion. The bounded poll also recovers a
            // disconnected worker or failed wake while the input queue is quiet.
            let handle = handle.filter(|_| use_event);
            let count = u32::from(handle.is_some());
            let result = unsafe {
                MsgWaitForMultipleObjectsEx(
                    count,
                    handle.as_ref().map_or(null(), std::ptr::from_ref),
                    250,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                )
            };
            if (count == 1 && result == WAIT_OBJECT_0) || result == WAIT_TIMEOUT {
                submit_pending();
                continue;
            }
            if result == WAIT_FAILED {
                // A failed handle can still have a live sender. Keep polling its reply.
                if count == 0 {
                    break;
                }
                use_event = false;
                continue;
            }
            if unsafe { PeekMessageW(&mut message, 0, 0, 0, PM_REMOVE) } == 0 {
                continue;
            }
        } else if unsafe { GetMessageW(&mut message, 0, 0, 0) } <= 0 {
            break;
        }
        if message.message == WM_QUIT {
            break;
        }
        let dialog_processed = (WM_KEYFIRST..=WM_KEYLAST).contains(&message.message)
            && main_window != 0
            && (message.hwnd == main_window || unsafe { IsChild(main_window, message.hwnd) != 0 })
            && unsafe { IsDialogMessageW(main_window, &message) != 0 };
        if !dialog_processed {
            unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        if busy {
            submit_pending();
        }
    }
}
