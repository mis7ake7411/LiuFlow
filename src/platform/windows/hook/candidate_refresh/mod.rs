use std::cell::RefCell;

use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::PostMessageW};

use super::super::runtime::WM_REFRESH;

#[derive(Default)]
struct CandidateRefreshWake {
    pending: bool,
}

impl CandidateRefreshWake {
    fn request(&mut self, post: impl FnOnce() -> bool) -> bool {
        if self.pending {
            return true;
        }

        self.pending = true;
        if post() {
            true
        } else {
            self.pending = false;
            false
        }
    }

    fn consume(&mut self) -> bool {
        std::mem::replace(&mut self.pending, false)
    }

    fn clear(&mut self) {
        self.pending = false;
    }
}

thread_local! {
    static PENDING_REFRESH: RefCell<CandidateRefreshWake> = RefCell::new(CandidateRefreshWake::default());
}

pub(super) fn request_candidate_refresh(window: HWND) -> bool {
    PENDING_REFRESH.with_borrow_mut(|wake| {
        wake.request(|| unsafe { PostMessageW(window, WM_REFRESH, 0, 0) != 0 })
    })
}

pub(super) fn consume_candidate_refresh() {
    PENDING_REFRESH.with_borrow_mut(|wake| {
        wake.consume();
    });
}

pub(super) fn clear_candidate_refresh() {
    PENDING_REFRESH.with_borrow_mut(CandidateRefreshWake::clear);
}

#[cfg(test)]
mod tests;
