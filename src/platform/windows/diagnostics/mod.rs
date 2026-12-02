use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

mod event;
mod file;
pub(super) mod instrumentation;
mod process;
#[cfg(test)]
mod tests;

pub(super) use event::{Event, FocusState, ForegroundState, ModeState, SendState};
use file::{create_unique_log, format_utc_timestamp};
use process::{ProcessNameCache, UNKNOWN_EXE};

const MAX_FILE_BYTES: usize = 1024 * 1024;
const QUEUE_CAPACITY: usize = 256;
const FINISH_TIMEOUT: Duration = Duration::from_secs(2);
const FOOTER_RESERVE_BYTES: usize = 256;
static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1);

pub(super) struct FinishReport {
    pub path: PathBuf,
    pub write_errors: Vec<io::ErrorKind>,
    /// Number of producer events rejected because the bounded queue was full.
    pub dropped_events: u64,
    pub size_discarded_events: u64,
    pub write_failed_events: u64,
    pub truncated: bool,
    pub drain_timed_out: bool,
    pub worker_failed: bool,
}

pub(super) struct Session {
    session_id: u64,
    path: PathBuf,
    sender: Option<SyncSender<QueuedEvent>>,
    report_receiver: Receiver<WorkerReport>,
    accepting: Arc<AtomicBool>,
    started_at: Instant,
    queue_drops: Arc<AtomicU64>,
    finished: bool,
}

impl Session {
    /// Creates a new log file in the caller-provided diagnostics directory.
    pub(super) fn start(dir: &Path) -> io::Result<Self> {
        start_inner(dir, MAX_FILE_BYTES)
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn session_id(&self) -> u64 {
        self.session_id
    }

    pub(super) fn is_accepting(&self) -> bool {
        self.accepting.load(Ordering::Acquire)
    }

    /// Queues a typed event without waiting for the writer or querying process metadata.
    pub(super) fn observe(
        &self,
        event: Event,
        foreground_pid: Option<u32>,
        focus_pid: Option<u32>,
        duration: Duration,
    ) -> ObserveStatus {
        if !self.is_accepting() {
            return ObserveStatus::Inactive;
        }

        let Some(sender) = self.sender.as_ref() else {
            return ObserveStatus::Inactive;
        };

        let queued = QueuedEvent {
            relative_ms: self.started_at.elapsed().as_millis(),
            event,
            foreground_pid,
            focus_pid,
            duration_us: duration.as_micros(),
        };
        enqueue(sender, queued, &self.queue_drops)
    }

    /// Closes the queue and waits at most two seconds for queued records and flush.
    pub(super) fn finish(mut self) -> FinishReport {
        self.accepting.store(false, Ordering::Release);
        self.sender.take();

        let path = self.path.clone();
        let report = match self.report_receiver.recv_timeout(FINISH_TIMEOUT) {
            Ok(report) => FinishReport::from_worker(path, report),
            Err(RecvTimeoutError::Timeout) => FinishReport {
                path,
                write_errors: Vec::new(),
                dropped_events: self.queue_drops.load(Ordering::Relaxed),
                size_discarded_events: 0,
                write_failed_events: 0,
                truncated: false,
                drain_timed_out: true,
                worker_failed: false,
            },
            Err(RecvTimeoutError::Disconnected) => FinishReport {
                path,
                write_errors: Vec::new(),
                dropped_events: self.queue_drops.load(Ordering::Relaxed),
                size_discarded_events: 0,
                write_failed_events: 0,
                truncated: false,
                drain_timed_out: false,
                worker_failed: true,
            },
        };
        self.finished = true;
        report
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.accepting.store(false, Ordering::Release);
        self.sender.take();
        if !self.finished {
            let _ = self.report_receiver.recv_timeout(FINISH_TIMEOUT);
            self.finished = true;
        }
    }
}

impl FinishReport {
    fn from_worker(path: PathBuf, report: WorkerReport) -> Self {
        Self {
            path,
            write_errors: report.write_errors,
            dropped_events: report.dropped_events,
            size_discarded_events: report.size_discarded_events,
            write_failed_events: report.write_failed_events,
            truncated: report.truncated,
            drain_timed_out: false,
            worker_failed: false,
        }
    }
}

struct QueuedEvent {
    relative_ms: u128,
    event: Event,
    foreground_pid: Option<u32>,
    focus_pid: Option<u32>,
    duration_us: u128,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ObserveStatus {
    Queued,
    QueueFull,
    Inactive,
    WorkerStopped,
}

fn enqueue(
    sender: &SyncSender<QueuedEvent>,
    event: QueuedEvent,
    dropped: &AtomicU64,
) -> ObserveStatus {
    match sender.try_send(event) {
        Ok(()) => ObserveStatus::Queued,
        Err(TrySendError::Full(_)) => {
            dropped.fetch_add(1, Ordering::Relaxed);
            ObserveStatus::QueueFull
        }
        Err(TrySendError::Disconnected(_)) => ObserveStatus::WorkerStopped,
    }
}

struct WorkerReport {
    write_errors: Vec<io::ErrorKind>,
    dropped_events: u64,
    size_discarded_events: u64,
    write_failed_events: u64,
    truncated: bool,
}

fn worker_loop<W: Write>(
    mut writer: W,
    receiver: Receiver<QueuedEvent>,
    max_bytes: usize,
    initial_bytes: usize,
    accepting: Arc<AtomicBool>,
    queue_drops: Arc<AtomicU64>,
) -> WorkerReport {
    let mut bytes_written = initial_bytes;
    let mut write_errors = Vec::new();
    let mut write_failed = false;
    let mut write_failed_events = 0;
    let mut size_discarded_events = 0;
    let mut truncated = false;
    let mut process_names = ProcessNameCache::default();

    for queued in receiver {
        if write_failed {
            write_failed_events += 1;
            continue;
        }
        if truncated {
            size_discarded_events += 1;
            continue;
        }

        let foreground = queued
            .foreground_pid
            .map(|pid| process_names.resolve(pid))
            .unwrap_or_else(|| UNKNOWN_EXE.to_owned());
        let focus = queued
            .focus_pid
            .map(|pid| process_names.resolve(pid))
            .unwrap_or_else(|| UNKNOWN_EXE.to_owned());
        let line = format!(
            "{}\t{}\t{}\t{}\t{}\n",
            queued.relative_ms,
            foreground,
            focus,
            queued.event.category(),
            queued.duration_us
        );

        let record_limit = max_bytes.saturating_sub(FOOTER_RESERVE_BYTES);
        if bytes_written.saturating_add(line.len()) > record_limit {
            size_discarded_events += 1;
            truncated = true;
            accepting.store(false, Ordering::Release);
            continue;
        }

        if let Err(error) = writer.write_all(line.as_bytes()) {
            write_errors.push(error.kind());
            write_failed = true;
            write_failed_events += 1;
            accepting.store(false, Ordering::Release);
            continue;
        }
        bytes_written += line.len();
    }

    let dropped_events = queue_drops.load(Ordering::Relaxed);
    if !write_failed {
        let footer = format!(
            "# end queue_dropped={} size_discarded={} write_failed={} truncated={}\n",
            dropped_events, size_discarded_events, write_failed_events, truncated
        );
        if bytes_written.saturating_add(footer.len()) <= max_bytes {
            if let Err(error) = writer.write_all(footer.as_bytes()) {
                write_errors.push(error.kind());
            }
        } else {
            write_errors.push(io::ErrorKind::InvalidData);
        }
    }

    if let Err(error) = writer.flush() {
        write_errors.push(error.kind());
    }
    accepting.store(false, Ordering::Release);

    WorkerReport {
        write_errors,
        dropped_events,
        size_discarded_events,
        write_failed_events,
        truncated,
    }
}

fn start_inner(dir: &Path, max_bytes: usize) -> io::Result<Session> {
    let started_at_wall_clock = SystemTime::now();
    let started_at_text = format_utc_timestamp(started_at_wall_clock);
    let header = format!(
        "# liuflow diagnostics v1\n# liuflow_version={}\n# started_at_utc={}\nelapsed_ms\tforeground_exe\tfocus_exe\tcategory\tduration_us\n",
        env!("CARGO_PKG_VERSION"),
        started_at_text
    );

    if max_bytes < header.len().saturating_add(FOOTER_RESERVE_BYTES) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "diagnostic log size limit is too small",
        ));
    }

    fs::create_dir_all(dir)?;
    let (path, mut file) = create_unique_log(dir, &started_at_text)?;
    if let Err(error) = file
        .write_all(header.as_bytes())
        .and_then(|()| file.flush())
    {
        drop(file);
        let _ = fs::remove_file(&path);
        return Err(error);
    }

    let (sender, receiver) = mpsc::sync_channel(QUEUE_CAPACITY);
    let (report_sender, report_receiver) = mpsc::sync_channel(1);
    let accepting = Arc::new(AtomicBool::new(true));
    let queue_drops = Arc::new(AtomicU64::new(0));
    let worker_accepting = Arc::clone(&accepting);
    let worker_queue_drops = Arc::clone(&queue_drops);
    let header_bytes = header.len();
    let worker = thread::Builder::new()
        .name("liuflow-diagnostics-writer".to_owned())
        .spawn(move || {
            let report = worker_loop(
                file,
                receiver,
                max_bytes,
                header_bytes,
                worker_accepting,
                worker_queue_drops,
            );
            let _ = report_sender.send(report);
        });

    if let Err(error) = worker {
        let _ = fs::remove_file(&path);
        return Err(error);
    }

    Ok(Session {
        session_id: NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed),
        path,
        sender: Some(sender),
        report_receiver,
        accepting,
        started_at: Instant::now(),
        queue_drops,
        finished: false,
    })
}
