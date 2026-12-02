use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use super::*;
use crate::platform::windows::input::focus::FocusTarget;
use liuflow::core::exclusions::ExclusionRules;

fn request(id: u64, text: &str, cancelled: Arc<AtomicBool>) -> Request {
    Request {
        id,
        target: FocusTarget::win32(1, 2, 3),
        text: text.to_owned(),
        rules: ExclusionRules::new(&[], &[]),
        cancelled,
        enqueued_at: None,
        diagnostic_session_id: None,
        diagnostic_process_ids: (None, None),
    }
}

fn completion(id: u64) -> Completion {
    Completion {
        id,
        result: Ok(()),
        timings: SendTimings::default(),
        queue_wait: None,
        elapsed: Some(Duration::ZERO),
        diagnostic_session_id: None,
        diagnostic_process_ids: (None, None),
    }
}

impl Worker {
    pub(in crate::platform::windows) fn start_with(
        execute: impl FnMut(Request, &AtomicBool) -> Completion + Send + 'static,
        wake: impl FnMut() -> Result<(), ()> + Send + 'static,
    ) -> Result<Self, StartError> {
        Self::spawn(execute, wake, None)
    }
}

#[test]
fn worker_serializes_one_active_send_and_rejects_a_full_request_channel() {
    let (entered_sender, entered_receiver) = mpsc::channel();
    let (release_sender, release_receiver) = mpsc::sync_channel(2);
    let (wake_sender, wake_receiver) = mpsc::channel();
    let worker = Worker::start_with(
        move |request, _| {
            entered_sender
                .send(request.text.clone())
                .expect("test should observe each dispatched item");
            release_receiver
                .recv_timeout(Duration::from_secs(2))
                .expect("test should release the gated sender");
            completion(request.id)
        },
        move || wake_sender.send(()).map_err(|_| ()),
    )
    .expect("worker should start");

    let first = worker
        .submit(request(1, "first", Arc::new(AtomicBool::new(false))))
        .expect("first request should enter the worker");
    assert_eq!(
        entered_receiver.recv_timeout(Duration::from_secs(1)),
        Ok("first".to_owned())
    );

    let second = worker
        .submit(request(2, "second", Arc::new(AtomicBool::new(false))))
        .expect("one request may wait behind the active send");
    let rejected_cancelled = Arc::new(AtomicBool::new(false));
    assert!(matches!(
        worker.submit(request(3, "third", Arc::clone(&rejected_cancelled))),
        Err(SubmitError::Busy)
    ));
    assert!(rejected_cancelled.load(Ordering::Acquire));
    assert!(matches!(first.try_recv(), Err(mpsc::TryRecvError::Empty)));

    release_sender.send(()).expect("release first send");
    assert_eq!(first.recv_timeout(Duration::from_secs(1)).unwrap().id, 1);
    wake_receiver
        .recv_timeout(Duration::from_secs(1))
        .expect("first completion should wake the UI");
    assert_eq!(
        entered_receiver.recv_timeout(Duration::from_secs(1)),
        Ok("second".to_owned())
    );

    release_sender.send(()).expect("release second send");
    assert_eq!(second.recv_timeout(Duration::from_secs(1)).unwrap().id, 2);
    wake_receiver
        .recv_timeout(Duration::from_secs(1))
        .expect("second completion should wake the UI");
    assert!(entered_receiver.try_recv().is_err());
}

#[test]
fn completion_is_delivered_even_when_the_primary_wake_fails() {
    let (wake_attempt_sender, wake_attempt_receiver) = mpsc::channel();
    let worker = Worker::start_with(
        |request, _| completion(request.id),
        move || {
            wake_attempt_sender.send(()).map_err(|_| ())?;
            Err(())
        },
    )
    .expect("worker should start");

    let completion_receiver = worker
        .submit(request(4, "wake failure", Arc::new(AtomicBool::new(false))))
        .expect("request should be submitted");
    assert_eq!(
        completion_receiver
            .recv_timeout(Duration::from_secs(1))
            .unwrap()
            .id,
        4
    );
    wake_attempt_receiver
        .recv_timeout(Duration::from_secs(1))
        .expect("worker should attempt its wake after delivering completion");
}

#[test]
fn shutdown_rejects_new_requests_and_marks_them_cancelled() {
    let worker = Worker::start_with(|request, _| completion(request.id), || Ok(()))
        .expect("worker should start");
    worker.shutdown();

    let cancelled = Arc::new(AtomicBool::new(false));
    assert!(matches!(
        worker.submit(request(5, "after shutdown", Arc::clone(&cancelled))),
        Err(SubmitError::Unavailable)
    ));
    assert!(cancelled.load(Ordering::Acquire));
}

#[test]
fn worker_executes_only_the_submitted_request_without_retrying_a_partial_result() {
    let (executions_sender, executions_receiver) = mpsc::channel();
    let worker = Worker::start_with(
        move |request, _| {
            executions_sender
                .send(request.id)
                .expect("test should count the one execution");
            Completion {
                id: request.id,
                result: Err(SendError::Partial(1, 2)),
                timings: SendTimings::default(),
                queue_wait: None,
                elapsed: Some(Duration::ZERO),
                diagnostic_session_id: None,
                diagnostic_process_ids: (None, None),
            }
        },
        || Ok(()),
    )
    .expect("worker should start");

    let completion_receiver = worker
        .submit(request(6, "partial", Arc::new(AtomicBool::new(false))))
        .expect("request should be submitted");
    let completion = completion_receiver
        .recv_timeout(Duration::from_secs(1))
        .expect("completion should arrive");
    assert!(matches!(completion.result, Err(SendError::Partial(1, 2))));
    assert_eq!(
        executions_receiver.recv_timeout(Duration::from_secs(1)),
        Ok(6)
    );
    assert!(executions_receiver.try_recv().is_err());
}

#[test]
fn request_completion_preserves_diagnostic_session_and_skips_unrequested_timing() {
    let cancelled = Arc::new(AtomicBool::new(true));
    let measured = execute_request(
        Request {
            id: 7,
            target: FocusTarget::win32(1, 2, 3),
            text: "cancel before send".to_owned(),
            rules: ExclusionRules::new(&[], &[]),
            cancelled: Arc::clone(&cancelled),
            enqueued_at: Some(Instant::now()),
            diagnostic_session_id: Some(73),
            diagnostic_process_ids: (Some(11), Some(12)),
        },
        &AtomicBool::new(false),
    );

    assert!(matches!(measured.result, Err(SendError::Cancelled)));
    assert_eq!(measured.diagnostic_session_id, Some(73));
    assert_eq!(measured.diagnostic_process_ids, (Some(11), Some(12)));
    assert!(measured.queue_wait.is_some());
    assert!(measured.elapsed.is_some());
    assert_eq!(measured.timings.preparation, None);
    assert_eq!(measured.timings.guard, None);
    assert_eq!(measured.timings.send_input, None);

    let unmeasured = execute_request(
        Request {
            id: 8,
            target: FocusTarget::win32(1, 2, 3),
            text: "cancel before send".to_owned(),
            rules: ExclusionRules::new(&[], &[]),
            cancelled,
            enqueued_at: Some(Instant::now()),
            diagnostic_session_id: None,
            diagnostic_process_ids: (None, None),
        },
        &AtomicBool::new(false),
    );

    assert!(matches!(unmeasured.result, Err(SendError::Cancelled)));
    assert_eq!(unmeasured.queue_wait, None);
    assert_eq!(unmeasured.elapsed, None);
    assert_eq!(unmeasured.timings.preparation, None);
    assert_eq!(unmeasured.timings.guard, None);
    assert_eq!(unmeasured.timings.send_input, None);
}
