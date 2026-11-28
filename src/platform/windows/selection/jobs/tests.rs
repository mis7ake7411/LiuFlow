use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use liuflow::core::dictionary::Dictionary;
use liuflow::core::engine::OutputScript;
use windows_sys::Win32::Foundation::HWND;

use crate::platform::windows::send_text::prepare_text;

use super::*;

#[test]
fn selection_backend_rejects_manual_compatibility_targets() {
    assert!(matches!(
        backend_route(FocusTarget::compatibility(10, 11, 12, 7)),
        Err(JobError::Unavailable)
    ));
}

#[derive(Clone, Copy)]
enum Effect {
    None,
    Cancel,
    InvalidateActivity,
}

struct FakeBackend {
    text: String,
    capture_effect: Effect,
    validate_effect: Effect,
    validation_changed: bool,
    activity: Option<Arc<AtomicBool>>,
    captures: usize,
    validations: usize,
}

impl FakeBackend {
    fn new(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            capture_effect: Effect::None,
            validate_effect: Effect::None,
            validation_changed: false,
            activity: None,
            captures: 0,
            validations: 0,
        }
    }

    fn apply_effect(&self, effect: Effect, cancelled: &AtomicBool) {
        match effect {
            Effect::None => {}
            Effect::Cancel => cancelled.store(true, Ordering::Release),
            Effect::InvalidateActivity => {
                if let Some(activity) = &self.activity {
                    activity.store(false, Ordering::Release);
                }
            }
        }
    }
}

impl SelectionBackend for FakeBackend {
    type Snapshot = ();

    fn capture(
        &mut self,
        _target: FocusTarget,
        cancelled: &Arc<AtomicBool>,
        _deadline: Instant,
        _activity_current: &dyn Fn() -> bool,
    ) -> Result<Captured<Self::Snapshot>, JobError> {
        self.captures += 1;
        self.apply_effect(self.capture_effect, cancelled);
        Ok(Captured {
            snapshot: (),
            text: self.text.clone(),
        })
    }

    fn validate(
        &mut self,
        _snapshot: &Self::Snapshot,
        cancelled: &Arc<AtomicBool>,
        _deadline: Instant,
        _activity_current: &dyn Fn() -> bool,
    ) -> Result<(), JobError> {
        self.validations += 1;
        self.apply_effect(self.validate_effect, cancelled);
        if self.validation_changed {
            Err(JobError::Changed)
        } else {
            Ok(())
        }
    }
}

fn dictionary(source: &str) -> Arc<Dictionary> {
    Arc::new(Dictionary::from_json_str(source).expect("synthetic dictionary should load"))
}

fn input(kind: ConversionKind, script: OutputScript, dictionary: Arc<Dictionary>) -> JobInput {
    JobInput {
        id: 41,
        target: FocusTarget::win32(1 as HWND, 1 as HWND, 2),
        dictionary,
        kind,
        script,
        cancelled: Arc::new(AtomicBool::new(false)),
        deadline: Instant::now() + Duration::from_secs(2),
    }
}

fn run_recording(
    input: JobInput,
    backend: &mut FakeBackend,
    activity_current: impl Fn() -> bool,
) -> (Completion, Option<String>, usize) {
    let mut prepared_text = None;
    let prepare_calls = Cell::new(0usize);
    let completion = execute_with(input, backend, activity_current, |text| {
        prepare_calls.set(prepare_calls.get() + 1);
        prepared_text = Some(text.to_owned());
        prepare_text(text)
    });
    (completion, prepared_text, prepare_calls.get())
}

fn prepared_ok(completion: &Completion) -> bool {
    matches!(&completion.result, Ok(Some(_)))
}

#[test]
fn converts_selected_codes_and_prepares_text_on_the_job_path() {
    let mut backend = FakeBackend::new("a b");
    let (completion, prepared_text, prepare_calls) = run_recording(
        input(
            ConversionKind::CodesToText,
            OutputScript::Traditional,
            dictionary(r#"{"chardefs":{"a":["你"],"b":["好"]}}"#),
        ),
        &mut backend,
        || true,
    );

    assert_eq!(completion.id, 41);
    assert_eq!(prepared_text.as_deref(), Some("你好"));
    assert_eq!(prepare_calls, 1);
    assert!(prepared_ok(&completion));
    assert_eq!(backend.validations, 1);
}

#[test]
fn converts_selected_text_to_codes_and_applies_simplified_script() {
    let mut backend = FakeBackend::new("漢");
    let (completion, prepared_text, prepare_calls) = run_recording(
        input(
            ConversionKind::TextToCodes,
            OutputScript::Simplified,
            dictionary(r#"{"chardefs":{"漢":["漢"]}}"#),
        ),
        &mut backend,
        || true,
    );

    assert_eq!(prepared_text.as_deref(), Some("汉"));
    assert_eq!(prepare_calls, 1);
    assert!(prepared_ok(&completion));
    assert_eq!(backend.validations, 1);
}

#[test]
fn applies_simplified_script_to_codes_to_text_output() {
    let mut backend = FakeBackend::new("a");
    let (completion, prepared_text, _) = run_recording(
        input(
            ConversionKind::CodesToText,
            OutputScript::Simplified,
            dictionary(r#"{"chardefs":{"a":["漢"]}}"#),
        ),
        &mut backend,
        || true,
    );

    assert_eq!(prepared_text.as_deref(), Some("汉"));
    assert!(prepared_ok(&completion));
}

#[test]
fn empty_conversion_skips_preparation_and_validation() {
    let mut backend = FakeBackend::new(" \n\t");
    let (completion, prepared_text, prepare_calls) = run_recording(
        input(
            ConversionKind::CodesToText,
            OutputScript::Traditional,
            dictionary(r#"{"chardefs":{"a":["你"]}}"#),
        ),
        &mut backend,
        || true,
    );

    assert!(matches!(completion.result, Ok(None)));
    assert!(prepared_text.is_none());
    assert_eq!(prepare_calls, 0);
    assert_eq!(backend.validations, 0);
}

#[test]
fn cancelled_before_capture_expires_the_job_without_reading_selection() {
    let input = input(
        ConversionKind::CodesToText,
        OutputScript::Traditional,
        dictionary(r#"{"chardefs":{"a":["你"]}}"#),
    );
    input.cancelled.store(true, Ordering::Release);
    let cancelled = Arc::clone(&input.cancelled);
    let mut backend = FakeBackend::new("a");

    let (completion, _, _) = run_recording(input, &mut backend, || true);

    assert!(matches!(completion.result, Err(JobError::Cancelled)));
    assert_eq!(backend.captures, 0);
    assert!(cancelled.load(Ordering::Acquire));
}

#[test]
fn expired_before_capture_does_not_read_selection() {
    let mut input = input(
        ConversionKind::CodesToText,
        OutputScript::Traditional,
        dictionary(r#"{"chardefs":{"a":["你"]}}"#),
    );
    input.deadline = Instant::now() - Duration::from_millis(1);
    let cancelled = Arc::clone(&input.cancelled);
    let mut backend = FakeBackend::new("a");

    let (completion, _, _) = run_recording(input, &mut backend, || true);

    assert!(matches!(completion.result, Err(JobError::Expired)));
    assert_eq!(backend.captures, 0);
    assert!(cancelled.load(Ordering::Acquire));
}

#[test]
fn cancellation_during_capture_prevents_preparation_and_validation() {
    let input = input(
        ConversionKind::CodesToText,
        OutputScript::Traditional,
        dictionary(r#"{"chardefs":{"a":["你"]}}"#),
    );
    let cancelled = Arc::clone(&input.cancelled);
    let mut backend = FakeBackend::new("a");
    backend.capture_effect = Effect::Cancel;

    let (completion, prepared_text, prepare_calls) = run_recording(input, &mut backend, || true);

    assert!(matches!(completion.result, Err(JobError::Cancelled)));
    assert_eq!(backend.captures, 1);
    assert_eq!(backend.validations, 0);
    assert!(prepared_text.is_none());
    assert_eq!(prepare_calls, 0);
    assert!(cancelled.load(Ordering::Acquire));
}

#[test]
fn invalidated_mouse_activity_during_capture_prevents_ready_result() {
    let input = input(
        ConversionKind::CodesToText,
        OutputScript::Traditional,
        dictionary(r#"{"chardefs":{"a":["你"]}}"#),
    );
    let activity = Arc::new(AtomicBool::new(true));
    let activity_for_backend = Arc::clone(&activity);
    let mut backend = FakeBackend::new("a");
    backend.capture_effect = Effect::InvalidateActivity;
    backend.activity = Some(activity_for_backend);
    let cancelled = Arc::clone(&input.cancelled);

    let (completion, prepared_text, prepare_calls) =
        run_recording(input, &mut backend, || activity.load(Ordering::Acquire));

    assert!(matches!(completion.result, Err(JobError::Cancelled)));
    assert!(prepared_text.is_none());
    assert_eq!(prepare_calls, 0);
    assert_eq!(backend.validations, 0);
    assert!(cancelled.load(Ordering::Acquire));
}

#[test]
fn cancellation_during_validation_discards_prepared_output() {
    let input = input(
        ConversionKind::CodesToText,
        OutputScript::Traditional,
        dictionary(r#"{"chardefs":{"a":["你"]}}"#),
    );
    let cancelled = Arc::clone(&input.cancelled);
    let mut backend = FakeBackend::new("a");
    backend.validate_effect = Effect::Cancel;

    let (completion, prepared_text, prepare_calls) = run_recording(input, &mut backend, || true);

    assert!(matches!(completion.result, Err(JobError::Cancelled)));
    assert_eq!(backend.validations, 1);
    assert!(prepared_text.is_some());
    assert_eq!(prepare_calls, 1);
    assert!(cancelled.load(Ordering::Acquire));
}

#[test]
fn changed_selection_fails_closed_and_cancels_its_lease() {
    let input = input(
        ConversionKind::TextToCodes,
        OutputScript::Traditional,
        dictionary(r#"{"chardefs":{"a":["你"]}}"#),
    );
    let cancelled = Arc::clone(&input.cancelled);
    let mut backend = FakeBackend::new("你");
    backend.validation_changed = true;

    let (completion, _, _) = run_recording(input, &mut backend, || true);

    assert!(matches!(completion.result, Err(JobError::Changed)));
    assert!(cancelled.load(Ordering::Acquire));
}

#[test]
fn invalidated_mouse_activity_during_validation_discards_ready_result() {
    let input = input(
        ConversionKind::CodesToText,
        OutputScript::Traditional,
        dictionary(r#"{"chardefs":{"a":["你"]}}"#),
    );
    let activity = Arc::new(AtomicBool::new(true));
    let activity_for_backend = Arc::clone(&activity);
    let mut backend = FakeBackend::new("a");
    backend.validate_effect = Effect::InvalidateActivity;
    backend.activity = Some(activity_for_backend);
    let cancelled = Arc::clone(&input.cancelled);

    let (completion, prepared_text, _) =
        run_recording(input, &mut backend, || activity.load(Ordering::Acquire));

    assert!(matches!(completion.result, Err(JobError::Cancelled)));
    assert!(prepared_text.is_some());
    assert!(cancelled.load(Ordering::Acquire));
}

#[test]
fn full_and_disconnected_job_queues_fail_closed() {
    let (sender, _receiver) = std::sync::mpsc::sync_channel(1);
    sender
        .try_send(())
        .expect("first job should fill the queue");
    assert!(matches!(try_enqueue(&sender, ()), Err(SubmitError::Busy)));

    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    drop(receiver);
    assert!(matches!(
        try_enqueue(&sender, ()),
        Err(SubmitError::Unavailable)
    ));
}

struct LoopJob {
    id: usize,
    cancelled: Arc<AtomicBool>,
}

#[test]
fn shutdown_discards_queued_job_after_current_job_finishes() {
    let (job_sender, job_receiver) = std::sync::mpsc::sync_channel(1);
    let shutdown = Arc::new(AtomicBool::new(false));
    let worker_shutdown = Arc::clone(&shutdown);
    let (started_sender, started_receiver) = std::sync::mpsc::sync_channel(1);
    let (release_sender, release_receiver) = std::sync::mpsc::sync_channel(1);
    let (finished_sender, finished_receiver) = std::sync::mpsc::sync_channel(1);
    let executed = Arc::new(AtomicUsize::new(0));
    let worker_executed = Arc::clone(&executed);

    let _worker = std::thread::spawn(move || {
        dispatch_loop(
            job_receiver,
            &worker_shutdown,
            |job: LoopJob| {
                worker_executed.fetch_add(1, Ordering::AcqRel);
                if job.id == 1 {
                    started_sender
                        .send(())
                        .expect("test should be waiting for active job");
                    release_receiver
                        .recv_timeout(Duration::from_secs(2))
                        .expect("test should release active job within its deadline");
                }
            },
            |job| job.cancelled.store(true, Ordering::Release),
        );
        let _ = finished_sender.send(());
    });

    let active_cancelled = Arc::new(AtomicBool::new(false));
    job_sender
        .try_send(LoopJob {
            id: 1,
            cancelled: Arc::clone(&active_cancelled),
        })
        .expect("active job should enter the empty queue");
    started_receiver
        .recv_timeout(Duration::from_secs(1))
        .expect("worker should start the active job within its deadline");

    let queued_cancelled = Arc::new(AtomicBool::new(false));
    job_sender
        .try_send(LoopJob {
            id: 2,
            cancelled: Arc::clone(&queued_cancelled),
        })
        .expect("one queued job should fit behind the active job");

    request_shutdown(&shutdown);
    drop(job_sender);
    release_sender
        .send(())
        .expect("active job should receive its release signal");
    finished_receiver
        .recv_timeout(Duration::from_secs(1))
        .expect("worker loop should finish within its deadline");

    assert_eq!(executed.load(Ordering::Acquire), 1);
    assert!(!active_cancelled.load(Ordering::Acquire));
    assert!(queued_cancelled.load(Ordering::Acquire));
}
