use super::super::{PendingCommit, tests::test_runtime};
use super::*;
use liuflow::core::engine::{Action, Key};
use std::{sync::mpsc, time::Duration};
use windows_sys::Win32::{
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::{DestroyWindow, GetWindowTextW, IsWindowVisible},
};

struct RuntimeGuard;
impl Drop for RuntimeGuard {
    fn drop(&mut self) {
        if let Some(runtime) = RUNTIME.with_borrow_mut(Option::take) {
            if runtime.candidate_window != 0 {
                unsafe { DestroyWindow(runtime.candidate_window) };
            }
        }
    }
}

fn pending(runtime: &mut Runtime, target: FocusTarget, text: &str) {
    runtime
        .pending_commits
        .enqueue(
            PendingCommit {
                target,
                text: text.to_owned(),
            },
            || Ok(()),
        )
        .unwrap();
}

fn successful_reply(request: &worker::Request) -> worker::Completion {
    worker::Completion {
        id: request.id,
        result: Ok(()),
        timings: Default::default(),
        queue_wait: None,
        elapsed: None,
        diagnostic_session_id: None,
        diagnostic_process_ids: (None, None),
    }
}

#[test]
fn candidate_refresh_finishes_while_first_send_is_blocked_and_next_commit_waits() {
    let _guard = RuntimeGuard;
    let mut runtime = test_runtime();
    let target = FocusTarget::win32(71, 72, 73);
    let (entered, entry) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let (wake, completions) = mpsc::channel();
    runtime.send_queue.worker = Some(
        worker::Worker::start_with(
            move |request, _| {
                entered.send(request.text.clone()).unwrap();
                if request.text == "first" {
                    gate.recv_timeout(Duration::from_secs(5))
                        .expect("UI must release sender after candidate refresh");
                }
                successful_reply(&request)
            },
            move || wake.send(()).map_err(|_| ()),
        )
        .unwrap(),
    );
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let (popup, label) = unsafe { super::super::candidate::create(instance, 0) };
    assert_ne!(label, 0);
    runtime.candidate_window = popup;
    runtime.candidate_label = label;
    runtime.engine.set_enabled(true);
    pending(&mut runtime, target, "first");
    pending(&mut runtime, target, "second");
    RUNTIME.with_borrow_mut(|slot| *slot = Some(runtime));

    unsafe { super::super::window_proc(0, super::super::WM_SUBMIT, 0, 0) };
    assert_eq!(entry.recv_timeout(Duration::from_secs(2)).unwrap(), "first");
    RUNTIME.with_borrow_mut(|slot| {
        let runtime = slot.as_mut().unwrap();
        runtime.target = Some(target);
        assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    });
    unsafe { super::super::window_proc(0, super::super::WM_REFRESH, 0, 0) };
    let mut buffer = [0u16; 256];
    let used = unsafe { GetWindowTextW(label, buffer.as_mut_ptr(), buffer.len() as i32) };
    assert!(String::from_utf16_lossy(&buffer[..used as usize]).contains("啊"));
    assert_ne!(unsafe { IsWindowVisible(popup) }, 0);
    assert_eq!(
        entry.recv_timeout(Duration::from_millis(700)),
        Err(mpsc::RecvTimeoutError::Timeout)
    );
    release.send(()).unwrap();
    completions.recv_timeout(Duration::from_secs(2)).unwrap();
    submit_pending();
    assert_eq!(
        entry.recv_timeout(Duration::from_secs(2)).unwrap(),
        "second"
    );
    completions.recv_timeout(Duration::from_secs(2)).unwrap();
    submit_pending();
    RUNTIME.with_borrow(|slot| assert!(!slot.as_ref().unwrap().send_queue.is_active()));
}

#[test]
fn stale_worker_result_cannot_clear_commits_for_the_new_target() {
    let _guard = RuntimeGuard;
    let mut runtime = test_runtime();
    let (entered, entry) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let (wake, completions) = mpsc::channel();
    runtime.send_queue.worker = Some(
        worker::Worker::start_with(
            move |request, _| {
                entered.send(request.text.clone()).unwrap();
                let mut reply = successful_reply(&request);
                if request.text == "old" {
                    gate.recv_timeout(Duration::from_secs(3)).unwrap();
                    assert!(request.cancelled.load(Ordering::Acquire));
                    reply.result = Err(SendError::ExclusionUnavailable);
                }
                reply
            },
            move || wake.send(()).map_err(|_| ()),
        )
        .unwrap(),
    );
    let old = FocusTarget::win32(61, 62, 63);
    let new = FocusTarget::win32(71, 72, 73);
    pending(&mut runtime, old, "old");
    RUNTIME.with_borrow_mut(|slot| *slot = Some(runtime));
    submit_pending();
    assert_eq!(entry.recv_timeout(Duration::from_secs(1)).unwrap(), "old");
    RUNTIME.with_borrow_mut(|slot| {
        let runtime = slot.as_mut().unwrap();
        assert!(super::super::cancel_stale_foreground_input(
            runtime,
            new.foreground,
            Some(new)
        ));
        pending(runtime, new, "new");
    });
    release.send(()).unwrap();
    completions.recv_timeout(Duration::from_secs(2)).unwrap();
    submit_pending();
    assert_eq!(entry.recv_timeout(Duration::from_secs(2)).unwrap(), "new");
    completions.recv_timeout(Duration::from_secs(2)).unwrap();
    submit_pending();
    RUNTIME.with_borrow(|slot| assert_eq!(slot.as_ref().unwrap().last_exclusion_decision, None));
}

#[test]
fn navigation_cancels_fallback_send_while_strict_composition_remains_active() {
    let mut runtime = test_runtime();
    runtime.observed_compatibility_epoch = Some(7);
    runtime.engine.set_enabled(true);
    assert_eq!(runtime.engine.process(Key::Character('a')), Action::Updated);
    let strict = FocusTarget::win32(1, 2, 3);
    let fallback = FocusTarget::compatibility(1, 2, 3, 7);
    runtime.target = Some(strict);

    let (_completion_sender, completion_receiver) = mpsc::channel::<worker::Completion>();
    let cancelled = Arc::new(AtomicBool::new(false));
    runtime.send_queue.active = Some(ActiveSend {
        id: 1,
        target: fallback,
        cancelled: Arc::clone(&cancelled),
        receiver: completion_receiver,
    });

    assert!(super::super::compatibility::cancel_navigation_state(
        &mut runtime,
        Some(8),
    ));

    assert!(cancelled.load(Ordering::Acquire));
    assert!(runtime.send_queue.is_active());
    assert_eq!(runtime.engine.code(), Some("a"));
    assert_eq!(runtime.target, Some(strict));
}

#[test]
fn selection_waits_for_older_text_and_rechecks_the_ticket_before_reading() {
    let _guard = RuntimeGuard;
    let mut runtime = test_runtime();
    let command = Command::SelectedCodesToText;
    runtime.selected_text.seed_test_operation(command);
    let target = FocusTarget::win32(0, 0, u32::MAX);
    pending(&mut runtime, target, "before selection");
    RUNTIME.with_borrow_mut(|slot| *slot = Some(runtime));
    run_selected_command(0, command, 1);
    RUNTIME.with_borrow_mut(|slot| {
        let runtime = slot.as_mut().unwrap();
        assert_eq!(runtime.send_queue.deferred_selection, Some((0, command, 1)));
        assert_eq!(
            runtime.selected_text.submission_readiness(1, command),
            selected_text::SubmissionReadiness::Ready
        );
        runtime.selected_text.cancel();
        runtime.status = "組下一個字".to_owned();
    });
    resume_selection();
    RUNTIME.with_borrow(|slot| {
        let runtime = slot.as_ref().unwrap();
        assert!(runtime.send_queue.deferred_selection.is_none());
        assert_eq!(runtime.status, "組下一個字");
        assert_eq!(runtime.pending_commits.len(), 1);
    });
}

#[test]
fn native_message_loop_collects_worker_replies_and_finishes_the_fifo() {
    use std::{cell::Cell, time::Instant};
    use windows_sys::Win32::UI::WindowsAndMessaging::{KillTimer, PostQuitMessage, SetTimer};
    thread_local! { static DEADLINE: Cell<Option<Instant>> = const { Cell::new(None) }; }
    unsafe extern "system" fn check(_hwnd: HWND, _message: u32, _id: usize, _time: u32) {
        let done = RUNTIME.with_borrow(|slot| {
            slot.as_ref()
                .is_some_and(|r| r.pending_commits.is_empty() && !r.send_queue.is_active())
        });
        if done || DEADLINE.get().is_some_and(|end| Instant::now() >= end) {
            unsafe { PostQuitMessage(0) };
        }
    }
    let _guard = RuntimeGuard;
    let mut runtime = test_runtime();
    runtime.send_queue.worker = Some(worker::Worker::start().unwrap());
    // This identity cannot be a real focus target, so the system guard rejects
    // both jobs before issuing any input, whatever desktop the tests run on.
    let target = FocusTarget::win32(0, 0, u32::MAX);
    pending(&mut runtime, target, "first");
    pending(&mut runtime, target, "second");
    runtime.status = "queued".to_owned();
    runtime.send_queue.queued_status = Some(runtime.status.clone());
    RUNTIME.with_borrow_mut(|slot| *slot = Some(runtime));
    submit_pending();
    RUNTIME.with_borrow(|slot| {
        let runtime = slot.as_ref().unwrap();
        assert!(runtime.send_queue.is_active());
        assert_eq!(runtime.pending_commits.len(), 1);
    });
    DEADLINE.set(Some(Instant::now() + Duration::from_secs(5)));
    let timer = unsafe { SetTimer(0, 0, 25, Some(check)) };
    assert_ne!(timer, 0);
    super::super::message_loop::run(0);
    unsafe { KillTimer(0, timer) };
    RUNTIME.with_borrow(|slot| {
        let runtime = slot.as_ref().unwrap();
        assert!(runtime.pending_commits.is_empty());
        assert!(!runtime.send_queue.is_active());
        assert_eq!(runtime.status, "送字前焦點已變更，已取消且未重送。");
    });
}

#[test]
fn diagnostic_batch_anchor_switches_sessions_and_keeps_the_new_session_start() {
    let old_session_start = std::time::Instant::now();
    let new_session_start = old_session_start + std::time::Duration::from_millis(1);
    let later_new_session_enqueue = old_session_start + std::time::Duration::from_millis(2);
    let mut anchor = None;

    include_diagnostic_batch_anchor(
        &mut anchor,
        DiagnosticEnqueueTiming {
            session_id: 1,
            enqueued_at: old_session_start,
        },
        Some(1),
    );
    include_diagnostic_batch_anchor(
        &mut anchor,
        DiagnosticEnqueueTiming {
            session_id: 2,
            enqueued_at: new_session_start,
        },
        Some(2),
    );
    include_diagnostic_batch_anchor(
        &mut anchor,
        DiagnosticEnqueueTiming {
            session_id: 2,
            enqueued_at: later_new_session_enqueue,
        },
        Some(2),
    );

    assert_eq!(
        anchor,
        Some(DiagnosticEnqueueTiming {
            session_id: 2,
            enqueued_at: new_session_start,
        })
    );
}

#[test]
fn queue_rejection_warning_takes_precedence_over_last_send_result() {
    let warning = "送字佇列已滿；本次已取消且未重送。".to_owned();

    assert_eq!(
        commit_batch_status("文字已送出。".to_owned(), Some(warning.clone())),
        warning
    );
    assert_eq!(
        commit_batch_status("送字結果不完整。".to_owned(), None),
        "送字結果不完整。"
    );
}
