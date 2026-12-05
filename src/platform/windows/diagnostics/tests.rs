use super::*;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

struct TempDirectory(PathBuf);

impl TempDirectory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "liuflow-diagnostics-test-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).expect("create test directory");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn writes_typed_events_to_unique_versioned_logs_and_can_restart() {
    let temp = TempDirectory::new();
    let first = Session::start(temp.path()).expect("start first session");
    let first_path = first.path().to_path_buf();
    let first_session_id = first.session_id();
    assert_eq!(first_path.parent(), Some(temp.path()));
    assert!(first_path.extension().is_some_and(|ext| ext == "log"));

    assert_eq!(
        first.observe(
            Event::Mode(ModeState::Chinese),
            None,
            None,
            Duration::from_micros(83)
        ),
        ObserveStatus::Queued
    );
    first.observe(
        Event::Foreground(ForegroundState::Eligible),
        None,
        None,
        Duration::from_micros(120),
    );
    first.observe(
        Event::Focus(FocusState::StrictEditable),
        None,
        None,
        Duration::from_micros(450),
    );
    first.observe(
        Event::Send(SendState::Stale),
        None,
        None,
        Duration::from_micros(700),
    );
    first.observe(
        Event::Send(SendState::NoEventsAccepted),
        None,
        None,
        Duration::from_micros(750),
    );
    first.observe(
        Event::CandidateShown,
        None,
        None,
        Duration::from_micros(910),
    );

    let first_report = first.finish();
    assert_eq!(first_report.path, first_path);
    assert!(!first_report.drain_timed_out);
    assert!(!first_report.worker_failed);
    assert!(first_report.write_errors.is_empty());

    let first_log = fs::read(&first_path).expect("read first log");
    let first_log = std::str::from_utf8(&first_log).expect("UTF-8 log");
    assert!(first_log.contains("# liuflow diagnostics v1"));
    assert!(first_log.contains(env!("CARGO_PKG_VERSION")));
    assert!(first_log.contains("started_at_utc="));
    assert!(first_log.contains("mode_chinese"));
    assert!(first_log.contains("foreground_eligible"));
    assert!(first_log.contains("focus_strict_editable"));
    assert!(first_log.contains("send_stale"));
    assert!(first_log.contains("send_no_events_accepted"));
    assert!(first_log.contains("candidate_shown"));

    let second = Session::start(temp.path()).expect("restart session");
    assert_ne!(first_session_id, second.session_id());
    let second_report = second.finish();
    assert_ne!(first_report.path, second_report.path);
    assert!(second_report.path.exists());
}

#[test]
fn writes_input_phase_timings_with_the_existing_tsv_columns() {
    let temp = TempDirectory::new();
    let session = Session::start(temp.path()).expect("start session");
    let path = session.path().to_path_buf();
    for (event, duration) in [
        (Event::SendQueueWait, Duration::from_micros(11)),
        (Event::SendPreparation, Duration::from_micros(12)),
        (Event::SendGuard, Duration::from_micros(13)),
        (Event::SendInput, Duration::from_micros(14)),
        (Event::CandidateRefreshReturn, Duration::from_micros(15)),
        (
            Event::SendBatchCandidateRefreshReturn,
            Duration::from_micros(16),
        ),
        (
            Event::CandidateRefreshTextComposition,
            Duration::from_micros(17),
        ),
        (Event::CandidateRefreshLabelText, Duration::from_micros(18)),
        (
            Event::CandidateRefreshCursorWorkAreaMeasure,
            Duration::from_micros(19),
        ),
        (
            Event::CandidateRefreshChildLayout,
            Duration::from_micros(20),
        ),
        (
            Event::CandidateRefreshChildSetWindowPos,
            Duration::from_micros(21),
        ),
        (
            Event::CandidateRefreshPopupPresent,
            Duration::from_micros(22),
        ),
        (
            Event::CandidateRefreshPopupSetWindowPos,
            Duration::from_micros(23),
        ),
        (
            Event::CandidateRefreshShownDiagnosticPids,
            Duration::from_micros(24),
        ),
    ] {
        assert_eq!(
            session.observe(event, None, None, duration),
            ObserveStatus::Queued
        );
    }

    let report = session.finish();
    assert!(!report.drain_timed_out);
    assert!(!report.worker_failed);

    let log = fs::read_to_string(path).expect("read log");
    let header = log
        .lines()
        .find(|line| line.starts_with("elapsed_ms\t"))
        .expect("TSV header");
    assert_eq!(
        header,
        "elapsed_ms\tforeground_exe\tfocus_exe\tcategory\tduration_us"
    );
    for category in [
        "send_queue_wait",
        "send_prepare",
        "send_guard",
        "send_input",
        "candidate_refresh_return",
        "send_batch_candidate_refresh_return",
        "candidate_refresh_text_composition",
        "candidate_refresh_label_text",
        "candidate_refresh_cursor_work_area_measure",
        "candidate_refresh_child_layout",
        "candidate_refresh_child_set_window_pos",
        "candidate_refresh_popup_present",
        "candidate_refresh_popup_set_window_pos",
        "candidate_refresh_shown_diagnostic_pids",
    ] {
        assert!(
            log.lines().any(|line| {
                let fields = line.split('\t').collect::<Vec<_>>();
                fields.len() == 5 && fields[3] == category
            }),
            "missing TSV event {category}"
        );
    }
}

#[test]
fn reports_start_io_errors_without_creating_a_session() {
    let temp = TempDirectory::new();
    let file_instead_of_directory = temp.path().join("not-a-directory");
    fs::write(&file_instead_of_directory, b"x").expect("create blocking file");

    assert!(Session::start(&file_instead_of_directory).is_err());
}

#[test]
fn logs_only_a_sanitized_executable_basename_for_captured_pids() {
    let temp = TempDirectory::new();
    let session = Session::start(temp.path()).expect("start session");
    let path = session.path().to_path_buf();
    let process_path = std::env::current_exe().expect("current executable path");
    let full_process_path = process_path.to_string_lossy().into_owned();
    let expected_basename = process_path
        .file_name()
        .expect("executable basename")
        .to_string_lossy()
        .into_owned();

    session.observe(
        Event::Foreground(ForegroundState::Eligible),
        Some(std::process::id()),
        None,
        Duration::from_micros(12),
    );
    let report = session.finish();
    assert!(!report.drain_timed_out);

    let log = fs::read_to_string(path).expect("read log");
    assert!(!log.contains(&full_process_path));
    assert!(!log.contains(temp.path().to_string_lossy().as_ref()));

    #[cfg(windows)]
    assert!(log.contains(&expected_basename));
    #[cfg(not(windows))]
    assert!(log.contains("unknown"));

    assert!(!log.contains("keyboard-text-secret"));
    assert!(!log.contains("window-title-secret"));
}

#[test]
fn caps_file_size_and_marks_size_discard() {
    let temp = TempDirectory::new();
    let max_bytes = 2_048;
    let session = start_inner(temp.path(), max_bytes).expect("start bounded session");
    let path = session.path().to_path_buf();
    let mut queued_events = 0;

    for _ in 0..5_000 {
        match session.observe(Event::CandidateShown, None, None, Duration::from_micros(10)) {
            ObserveStatus::Queued => queued_events += 1,
            ObserveStatus::QueueFull | ObserveStatus::Inactive | ObserveStatus::WorkerStopped => {}
        }
    }

    assert!(
        queued_events >= 32,
        "only {queued_events} events entered the bounded queue; queue_dropped={}",
        session.queue_drops.load(Ordering::Relaxed)
    );
    wait_until_inactive(&session, queued_events, Duration::from_secs(2))
        .unwrap_or_else(|diagnostic| panic!("{diagnostic}"));
    assert!(!session.is_accepting());

    let report = session.finish();
    assert!(!report.drain_timed_out);
    assert!(!report.worker_failed);
    assert!(report.truncated);
    assert!(report.size_discarded_events > 0);
    assert!(fs::metadata(&path).expect("log metadata").len() <= max_bytes as u64);

    let log = fs::read_to_string(path).expect("read bounded log");
    assert!(log.contains("truncated=true"));
    assert!(log.contains("size_discarded="));
}

#[test]
fn writer_failures_are_reported_by_the_worker() {
    let (sender, receiver) = mpsc::sync_channel(1);
    sender
        .send(QueuedEvent {
            relative_ms: 1,
            event: Event::CandidateShown,
            foreground_pid: None,
            focus_pid: None,
            duration_us: 12,
        })
        .expect("queue event");
    drop(sender);

    let accepting = Arc::new(AtomicBool::new(true));
    let queue_drops = Arc::new(AtomicU64::new(0));
    let report = worker_loop(AlwaysFailWriter, receiver, 1_000, 0, accepting, queue_drops);

    assert_eq!(report.write_errors, vec![io::ErrorKind::BrokenPipe]);
    assert_eq!(report.write_failed_events, 1);
}

#[test]
fn full_bounded_queue_returns_without_blocking_and_counts_the_drop() {
    let (sender, _receiver) = mpsc::sync_channel(1);
    let dropped = AtomicU64::new(0);
    let first = queued_event(Event::CandidateShown, 0);
    let second = queued_event(Event::Send(SendState::Stale), 1);

    assert_eq!(enqueue(&sender, first, &dropped), ObserveStatus::Queued);
    assert_eq!(enqueue(&sender, second, &dropped), ObserveStatus::QueueFull);
    assert_eq!(dropped.load(Ordering::Relaxed), 1);
}

#[test]
fn pid_cache_rejects_a_reused_pid_with_a_different_creation_time() {
    let mut cache = ProcessNameCache::default();
    cache.insert(42, 100, "first.exe".to_owned());

    assert_eq!(cache.get(42, 100), Some("first.exe"));
    assert_eq!(cache.get(42, 101), None);

    cache.insert(42, 101, "second.exe".to_owned());
    assert_eq!(cache.get(42, 100), None);
    assert_eq!(cache.get(42, 101), Some("second.exe"));
}

struct AlwaysFailWriter;

impl Write for AlwaysFailWriter {
    fn write(&mut self, _buffer: &[u8]) -> io::Result<usize> {
        Err(io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn queued_event(event: Event, relative_ms: u128) -> QueuedEvent {
    QueuedEvent {
        relative_ms,
        event,
        foreground_pid: None,
        focus_pid: None,
        duration_us: 0,
    }
}

fn wait_until_inactive(
    session: &Session,
    queued_events: u64,
    timeout: Duration,
) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    while session.is_accepting() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(format!(
                "recorder still accepts events after {queued_events} queued events; queue_dropped={}, accepting={}",
                session.queue_drops.load(Ordering::Relaxed),
                session.is_accepting()
            ));
        }
        std::thread::park_timeout(remaining.min(Duration::from_millis(1)));
    }
    Ok(())
}
