use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};

use windows_sys::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{PostMessageW, WM_APP},
};

pub(in crate::platform::windows) const WM_COMPATIBILITY_CHANGED: u32 = WM_APP + 8;

const ENABLED_BIT: u64 = 1;
const MAX_EPOCH: u64 = u64::MAX >> 1;

struct Session {
    packed: AtomicU64,
    notification_window: AtomicIsize,
}

impl Session {
    const fn new() -> Self {
        Self {
            packed: AtomicU64::new(0),
            notification_window: AtomicIsize::new(0),
        }
    }

    fn set_notification_window(&self, window: HWND) {
        self.notification_window.store(window, Ordering::Release);
    }

    fn set_enabled(&self, enabled: bool) {
        let mut current = self.packed.load(Ordering::Acquire);
        loop {
            let currently_enabled = current & ENABLED_BIT != 0;
            let epoch = current >> 1;
            if currently_enabled == enabled {
                return;
            }

            let next = if epoch == MAX_EPOCH {
                if enabled {
                    return;
                }
                epoch << 1
            } else {
                ((epoch + 1) << 1) | u64::from(enabled)
            };
            match self.packed.compare_exchange_weak(
                current,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    self.notify_window();
                    return;
                }
                Err(observed) => current = observed,
            }
        }
    }

    fn is_enabled(&self) -> bool {
        self.packed.load(Ordering::Acquire) & ENABLED_BIT != 0
    }

    fn capture_epoch(&self) -> Option<u64> {
        let packed = self.packed.load(Ordering::Acquire);
        (packed & ENABLED_BIT != 0).then_some(packed >> 1)
    }

    fn is_current(&self, epoch: u64) -> bool {
        let packed = self.packed.load(Ordering::Acquire);
        packed & ENABLED_BIT != 0 && packed >> 1 == epoch
    }

    fn record_activity(&self) {
        let mut current = self.packed.load(Ordering::Acquire);
        loop {
            if current & ENABLED_BIT == 0 {
                return;
            }

            let epoch = current >> 1;
            let next = if epoch == MAX_EPOCH {
                epoch << 1
            } else {
                ((epoch + 1) << 1) | ENABLED_BIT
            };
            match self.packed.compare_exchange_weak(
                current,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    self.notify_window();
                    return;
                }
                Err(observed) => current = observed,
            }
        }
    }

    fn notify_window(&self) {
        let window = self.notification_window.load(Ordering::Acquire);
        if window != 0 {
            unsafe {
                PostMessageW(window, WM_COMPATIBILITY_CHANGED, 0, 0);
            }
        }
    }
}

static SESSION: Session = Session::new();

pub(in crate::platform::windows) fn set_notification_window(window: HWND) {
    SESSION.set_notification_window(window);
}

pub(in crate::platform::windows) fn set_enabled(enabled: bool) {
    SESSION.set_enabled(enabled);
}

pub(in crate::platform::windows) fn is_enabled() -> bool {
    SESSION.is_enabled()
}

pub(in crate::platform::windows) fn capture_epoch() -> Option<u64> {
    SESSION.capture_epoch()
}

pub(in crate::platform::windows) fn is_current(epoch: u64) -> bool {
    SESSION.is_current(epoch)
}

pub(in crate::platform::windows) fn record_activity() {
    SESSION.record_activity();
}

#[cfg(test)]
mod tests;
