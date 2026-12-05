use std::{
    cell::Cell,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Arc,
};

use windows_sys::Win32::UI::{
    Input::KeyboardAndMouse::{VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1, VK_XBUTTON2},
    WindowsAndMessaging::{
        WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE,
        WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_XBUTTONDOWN, WM_XBUTTONUP,
    },
};

use super::{
    GuardError, MouseStamp, SharedState, WorkerExitInvalidation, begin_stop, complete_startup,
    dispatch_mouse_callback, is_mouse_activity, wait_for_worker,
};

impl MouseStamp {
    pub(in crate::platform::windows) fn inactive_for_test() -> Self {
        Self {
            state: Arc::new(SharedState::new()),
            epoch: 0,
        }
    }
}

#[test]
fn mouse_stamp_is_clone_and_send() {
    fn assert_clone_send<T: Clone + Send>() {}
    assert_clone_send::<MouseStamp>();
}

#[test]
fn activity_messages_include_all_buttons_and_both_wheels_but_ignore_motion() {
    for message in [
        WM_LBUTTONDOWN,
        WM_LBUTTONUP,
        WM_RBUTTONDOWN,
        WM_RBUTTONUP,
        WM_MBUTTONDOWN,
        WM_MBUTTONUP,
        WM_XBUTTONDOWN,
        WM_XBUTTONUP,
        WM_MOUSEWHEEL,
        WM_MOUSEHWHEEL,
    ] {
        assert!(is_mouse_activity(message), "message {message:#x}");
    }
    assert!(!is_mouse_activity(WM_MOUSEMOVE));
}

#[test]
fn callback_always_chains_and_does_not_observe_negative_or_null_events() {
    let observed = Cell::new(0);
    let chained = Cell::new(0);

    let negative_result = dispatch_mouse_callback(
        -1,
        true,
        WM_LBUTTONDOWN,
        || observed.set(observed.get() + 1),
        || {
            chained.set(chained.get() + 1);
            73
        },
    );
    let null_result = dispatch_mouse_callback(
        0,
        false,
        WM_MOUSEWHEEL,
        || observed.set(observed.get() + 1),
        || {
            chained.set(chained.get() + 1);
            91
        },
    );

    assert_eq!(negative_result, 73);
    assert_eq!(null_result, 91);
    assert_eq!(observed.get(), 0);
    assert_eq!(chained.get(), 2);
}

#[test]
fn callback_observes_valid_activity_before_chaining() {
    let order = Cell::new(0);
    let result = dispatch_mouse_callback(
        0,
        true,
        WM_XBUTTONDOWN,
        || {
            assert_eq!(order.get(), 0);
            order.set(1);
        },
        || {
            assert_eq!(order.get(), 1);
            order.set(2);
            19
        },
    );

    assert_eq!(result, 19);
    assert_eq!(order.get(), 2);
}

#[test]
fn activity_and_stop_invalidate_captured_stamps() {
    let state = Arc::new(SharedState::new());
    state.activate();
    assert!(state.is_healthy());
    let activity_stamp = state.capture_stamp_with(|_| false).unwrap();
    state.record_activity();
    assert!(state.is_healthy());
    assert!(!activity_stamp.is_current());

    let stop_stamp = state.capture_stamp_with(|_| false).unwrap();
    state.invalidate();
    assert!(!state.is_healthy());
    assert!(!stop_stamp.is_current());
}

#[test]
fn epoch_overflow_marks_observation_unhealthy_instead_of_wrapping() {
    let state = Arc::new(SharedState::new());
    state.activate();
    state
        .epoch
        .store(u64::MAX, std::sync::atomic::Ordering::Relaxed);

    state.record_activity();

    assert!(!state.active.load(std::sync::atomic::Ordering::Acquire));
    assert!(state.capture_stamp_with(|_| false).is_none());
}

#[test]
fn capture_refuses_when_any_mouse_button_is_held() {
    let state = Arc::new(SharedState::new());
    state.activate();
    let mut queried = Vec::new();

    let stamp = state.capture_stamp_with(|key| {
        queried.push(key);
        key == VK_XBUTTON2 as i32
    });

    assert!(stamp.is_none());
    assert_eq!(
        queried,
        [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2].map(i32::from)
    );
}

#[test]
fn compatibility_activation_survives_mouse_activity_and_a_held_button() {
    let state = Arc::new(SharedState::new());
    state.activate();
    state.record_activity();

    assert!(
        state
            .capture_stamp_with(|key| key == VK_XBUTTON2 as i32)
            .is_none()
    );

    let mut enabled = false;
    let active = crate::platform::windows::runtime::compatibility::apply_preference_with_guards(
        true,
        true,
        true,
        true,
        || state.is_healthy(),
        |value| {
            enabled = value;
            if value {
                state.record_activity();
            }
        },
    );

    assert!(active);
    assert!(enabled);
    assert!(state.is_healthy());
    assert_eq!(state.epoch.load(std::sync::atomic::Ordering::Acquire), 2);
}

#[test]
fn compatibility_activation_is_disabled_if_mouse_observer_stops_during_publish() {
    let state = Arc::new(SharedState::new());
    state.activate();
    let mut enabled = false;

    let active = crate::platform::windows::runtime::compatibility::apply_preference_with_guards(
        true,
        true,
        true,
        true,
        || state.is_healthy(),
        |value| {
            enabled = value;
            if value {
                begin_stop(&state, |_| true);
            }
        },
    );

    assert!(!active);
    assert!(!enabled);
    assert!(!state.is_healthy());
}

#[test]
fn compatibility_activation_is_disabled_if_mouse_worker_exits_during_publish() {
    let state = Arc::new(SharedState::new());
    state.activate();
    let mut worker_exit = Some(WorkerExitInvalidation::new(Arc::clone(&state)));
    let mut enabled = false;

    let active = crate::platform::windows::runtime::compatibility::apply_preference_with_guards(
        true,
        true,
        true,
        true,
        || state.is_healthy(),
        |value| {
            enabled = value;
            if value {
                drop(worker_exit.take());
            }
        },
    );

    assert!(!active);
    assert!(!enabled);
    assert!(!state.is_healthy());
}

#[test]
fn cancel_before_ready_skips_publication_and_unhooks_a_late_install() {
    let state = Arc::new(SharedState::new());
    state
        .thread_id
        .store(0, std::sync::atomic::Ordering::Release);
    let post_called = Cell::new(false);
    assert!(begin_stop(&state, |_| {
        post_called.set(true);
        true
    }));
    assert!(!post_called.get());
    assert!(!state.should_continue_startup());

    let ready_called = Cell::new(false);
    let unhooked = Cell::new(false);
    let result = complete_startup(
        &state,
        || {
            ready_called.set(true);
            true
        },
        || {
            unhooked.set(true);
            Ok(())
        },
    );

    assert_eq!(result, Err(GuardError::StartupCancelled));
    assert!(!ready_called.get());
    assert!(unhooked.get());
}

#[test]
fn cancellation_racing_with_ready_unhooks_before_entering_the_message_loop() {
    let state = Arc::new(SharedState::new());
    state.activate();
    let unhooked = Cell::new(false);

    let result = complete_startup(
        &state,
        || {
            state
                .stop_requested
                .store(true, std::sync::atomic::Ordering::Release);
            true
        },
        || {
            unhooked.set(true);
            Ok(())
        },
    );

    assert_eq!(result, Err(GuardError::StartupCancelled));
    assert!(unhooked.get());
    assert!(!state.active.load(std::sync::atomic::Ordering::Acquire));
}

#[test]
fn failed_ready_transport_still_unhooks_and_reports_cleanup_failure() {
    let state = Arc::new(SharedState::new());
    let unhooked = Cell::new(false);

    let result = complete_startup(
        &state,
        || false,
        || {
            unhooked.set(true);
            Err(GuardError::UnhookFailed)
        },
    );

    assert_eq!(result, Err(GuardError::UnhookFailed));
    assert!(unhooked.get());
    assert!(!state.active.load(std::sync::atomic::Ordering::Acquire));
}

#[test]
fn failed_stop_post_invalidates_stamps_and_wait_remains_bounded() {
    let state = Arc::new(SharedState::new());
    state.activate();
    state
        .thread_id
        .store(42, std::sync::atomic::Ordering::Release);
    let stamp: MouseStamp = state.capture_stamp_with(|_| false).unwrap();

    assert!(!begin_stop(&state, |thread_id| thread_id == 0));
    assert!(!stamp.is_current());

    let requested_timeout = Cell::new(None);
    let joined = Cell::new(false);
    let result = wait_for_worker(
        |timeout| {
            requested_timeout.set(Some(timeout));
            Err(super::WaitError::Timeout)
        },
        || {
            joined.set(true);
            true
        },
    );

    assert_eq!(result, Err(GuardError::StopTimedOut));
    assert_eq!(requested_timeout.get(), Some(super::STOP_TIMEOUT));
    assert!(!joined.get());
}

#[test]
fn worker_scope_exit_invalidates_a_stamp_during_unwind() {
    let state = Arc::new(SharedState::new());
    state.activate();
    let stamp = state.capture_stamp_with(|_| false).unwrap();

    let unwind = catch_unwind(AssertUnwindSafe({
        let state = Arc::clone(&state);
        move || {
            let _exit = super::WorkerExitInvalidation::new(state);
            panic!("simulated worker unwind");
        }
    }));

    assert!(unwind.is_err());
    assert!(!stamp.is_current());
}

#[test]
fn worker_scope_exit_invalidates_a_stamp_on_normal_return() {
    let state = Arc::new(SharedState::new());
    state.activate();
    let stamp = state.capture_stamp_with(|_| false).unwrap();

    {
        let _exit = super::WorkerExitInvalidation::new(state);
    }

    assert!(!stamp.is_current());
}
