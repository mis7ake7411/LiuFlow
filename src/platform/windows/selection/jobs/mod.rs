#[cfg(test)]
mod tests;

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    thread,
    time::{Duration, Instant},
};

use liuflow::core::conversion::traditional_to_simplified;
use liuflow::core::dictionary::Dictionary;
use liuflow::core::engine::OutputScript;
use liuflow::core::selection_conversion::{codes_to_text, text_to_codes};
use windows_sys::Win32::UI::WindowsAndMessaging::GetClassNameW;

use crate::platform::windows::{
    browser_focus::{self, CapturedSelection, SelectionError, SelectionToken},
    input::{focus::FocusTarget, mouse_guard::MouseStamp},
    selection::scintilla::{self, NativeSelectionError, Snapshot},
    send_text::{PreparationError, PreparedText, prepare_text},
};

const REPLY_CHECK_INTERVAL: Duration = Duration::from_millis(25);

#[derive(Clone, Copy, Eq, PartialEq)]
pub(in crate::platform::windows) enum ConversionKind {
    CodesToText,
    TextToCodes,
}

pub(in crate::platform::windows) struct JobInput {
    pub(in crate::platform::windows) id: usize,
    pub(in crate::platform::windows) target: FocusTarget,
    pub(in crate::platform::windows) dictionary: Arc<Dictionary>,
    pub(in crate::platform::windows) kind: ConversionKind,
    pub(in crate::platform::windows) script: OutputScript,
    pub(in crate::platform::windows) cancelled: Arc<AtomicBool>,
    pub(in crate::platform::windows) deadline: Instant,
}

pub(in crate::platform::windows) struct Request {
    pub(in crate::platform::windows) input: JobInput,
    pub(in crate::platform::windows) mouse: MouseStamp,
}

pub(in crate::platform::windows) struct Completion {
    pub(in crate::platform::windows) id: usize,
    pub(in crate::platform::windows) result: Result<Option<PreparedText>, JobError>,
}

pub(in crate::platform::windows) enum JobError {
    Cancelled,
    Expired,
    Unavailable,
    NoSelection,
    NotWritable,
    UnsupportedSelection,
    Changed,
    Preparation(PreparationError),
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(in crate::platform::windows) enum SubmitError {
    Busy,
    Unavailable,
}

pub(in crate::platform::windows) struct Worker {
    sender: SyncSender<WorkerRequest>,
    shutdown: Arc<AtomicBool>,
}

impl Worker {
    pub(in crate::platform::windows) fn start() -> Result<Self, SubmitError> {
        let (sender, receiver) = mpsc::sync_channel(1);
        let shutdown = Arc::new(AtomicBool::new(false));
        let worker_shutdown = Arc::clone(&shutdown);
        thread::Builder::new()
            .name("liuflow-selection-conversion".to_owned())
            .spawn(move || worker_loop(receiver, worker_shutdown))
            .map_err(|_| SubmitError::Unavailable)?;
        Ok(Self { sender, shutdown })
    }

    pub(in crate::platform::windows) fn submit(
        &self,
        request: Request,
    ) -> Result<Receiver<Completion>, SubmitError> {
        let cancelled = Arc::clone(&request.input.cancelled);
        let (reply_sender, reply_receiver) = mpsc::sync_channel(1);
        match try_enqueue(
            &self.sender,
            WorkerRequest {
                request,
                reply_sender,
            },
        ) {
            Ok(()) => Ok(reply_receiver),
            Err(error) => {
                cancelled.store(true, Ordering::Release);
                Err(error)
            }
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        request_shutdown(&self.shutdown);
    }
}

struct WorkerRequest {
    request: Request,
    reply_sender: SyncSender<Completion>,
}

struct Captured<Snapshot> {
    snapshot: Snapshot,
    text: String,
}

trait SelectionBackend {
    type Snapshot;

    fn capture(
        &mut self,
        target: FocusTarget,
        cancelled: &Arc<AtomicBool>,
        deadline: Instant,
        activity_current: &dyn Fn() -> bool,
    ) -> Result<Captured<Self::Snapshot>, JobError>;

    fn validate(
        &mut self,
        snapshot: &Self::Snapshot,
        cancelled: &Arc<AtomicBool>,
        deadline: Instant,
        activity_current: &dyn Fn() -> bool,
    ) -> Result<(), JobError>;
}

enum SelectionSnapshot {
    Uia(SelectionToken),
    Scintilla(Snapshot),
}

struct WindowsSelectionBackend;

impl SelectionBackend for WindowsSelectionBackend {
    type Snapshot = SelectionSnapshot;

    fn capture(
        &mut self,
        target: FocusTarget,
        cancelled: &Arc<AtomicBool>,
        deadline: Instant,
        activity_current: &dyn Fn() -> bool,
    ) -> Result<Captured<Self::Snapshot>, JobError> {
        check_active(cancelled, deadline, activity_current)?;
        match backend_route(target)? {
            BackendRoute::Uia => {
                check_active(cancelled, deadline, activity_current)?;
                let receiver =
                    browser_focus::capture_selection(target, Arc::clone(cancelled), deadline)
                        .map_err(map_uia_error)?;
                let captured: CapturedSelection = wait_for_reply(
                    receiver,
                    cancelled,
                    deadline,
                    activity_current,
                    map_uia_error,
                )?;
                let token = captured.token();
                let text = captured.into_text();
                Ok(Captured {
                    snapshot: SelectionSnapshot::Uia(token),
                    text,
                })
            }
            BackendRoute::Scintilla => {
                check_active(cancelled, deadline, activity_current)?;
                let snapshot =
                    scintilla::capture(target, cancelled, deadline).map_err(map_native_error)?;
                let text = snapshot.text().to_owned();
                Ok(Captured {
                    snapshot: SelectionSnapshot::Scintilla(snapshot),
                    text,
                })
            }
        }
    }

    fn validate(
        &mut self,
        snapshot: &Self::Snapshot,
        cancelled: &Arc<AtomicBool>,
        deadline: Instant,
        activity_current: &dyn Fn() -> bool,
    ) -> Result<(), JobError> {
        check_active(cancelled, deadline, activity_current)?;
        match snapshot {
            SelectionSnapshot::Uia(token) => {
                check_active(cancelled, deadline, activity_current)?;
                let receiver = browser_focus::validate_selection(*token).map_err(map_uia_error)?;
                wait_for_reply(
                    receiver,
                    cancelled,
                    deadline,
                    activity_current,
                    map_uia_error,
                )
            }
            SelectionSnapshot::Scintilla(snapshot) => {
                scintilla::validate(snapshot, cancelled, deadline).map_err(map_native_error)
            }
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum BackendRoute {
    Uia,
    Scintilla,
}

fn backend_route(target: FocusTarget) -> Result<BackendRoute, JobError> {
    if target.compatibility_epoch().is_some() {
        return Err(JobError::Unavailable);
    }
    if target.uia_token.is_some() {
        return Ok(BackendRoute::Uia);
    }

    if target.focus == 0 {
        return Err(JobError::Unavailable);
    }
    let mut class_name = [0u16; 64];
    let length = unsafe {
        GetClassNameW(
            target.focus,
            class_name.as_mut_ptr(),
            class_name.len() as i32,
        )
    };
    if length <= 0 || length as usize >= class_name.len() {
        return Err(JobError::Unavailable);
    }
    let class_name =
        String::from_utf16(&class_name[..length as usize]).map_err(|_| JobError::Unavailable)?;
    match class_name.as_str() {
        "Scintilla" => Ok(BackendRoute::Scintilla),
        "Edit" | "RichEdit20W" | "RICHEDIT50W" | "RichEditD2DPT" => Ok(BackendRoute::Uia),
        _ => Err(JobError::UnsupportedSelection),
    }
}

fn map_uia_error(error: SelectionError) -> JobError {
    match error {
        SelectionError::Cancelled => JobError::Cancelled,
        SelectionError::Expired => JobError::Expired,
        SelectionError::Unavailable => JobError::Unavailable,
        SelectionError::NoSelection => JobError::NoSelection,
        SelectionError::MultipleSelections => JobError::UnsupportedSelection,
        SelectionError::NotWritable => JobError::NotWritable,
        SelectionError::Changed => JobError::Changed,
    }
}

fn map_native_error(error: NativeSelectionError) -> JobError {
    match error {
        NativeSelectionError::Cancelled => JobError::Cancelled,
        NativeSelectionError::Unavailable => JobError::Unavailable,
        NativeSelectionError::NoSelection => JobError::NoSelection,
        NativeSelectionError::NotWritable => JobError::NotWritable,
        NativeSelectionError::Changed => JobError::Changed,
        NativeSelectionError::UnsupportedSelection | NativeSelectionError::InvalidText => {
            JobError::UnsupportedSelection
        }
    }
}

fn wait_for_reply<T, Error>(
    receiver: Receiver<Result<T, Error>>,
    cancelled: &Arc<AtomicBool>,
    deadline: Instant,
    activity_current: &dyn Fn() -> bool,
    map_error: impl Fn(Error) -> JobError,
) -> Result<T, JobError> {
    loop {
        check_active(cancelled, deadline, activity_current)?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(JobError::Expired);
        }
        match receiver.recv_timeout(remaining.min(REPLY_CHECK_INTERVAL)) {
            Ok(Ok(value)) => {
                check_active(cancelled, deadline, activity_current)?;
                return Ok(value);
            }
            Ok(Err(error)) => {
                check_active(cancelled, deadline, activity_current)?;
                return Err(map_error(error));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                check_active(cancelled, deadline, activity_current)?;
                return Err(JobError::Unavailable);
            }
        }
    }
}

fn check_active(
    cancelled: &AtomicBool,
    deadline: Instant,
    activity_current: &dyn Fn() -> bool,
) -> Result<(), JobError> {
    if cancelled.load(Ordering::Acquire) {
        Err(JobError::Cancelled)
    } else if !activity_current() {
        Err(JobError::Cancelled)
    } else if Instant::now() >= deadline {
        Err(JobError::Expired)
    } else {
        Ok(())
    }
}

fn execute_with<B, Activity, Prepare>(
    input: JobInput,
    backend: &mut B,
    activity_current: Activity,
    prepare: Prepare,
) -> Completion
where
    B: SelectionBackend,
    Activity: Fn() -> bool,
    Prepare: FnOnce(&str) -> Result<PreparedText, PreparationError>,
{
    let id = input.id;
    let result = execute_inner(&input, backend, &activity_current, prepare);
    if result.is_err() {
        input.cancelled.store(true, Ordering::Release);
    }
    Completion { id, result }
}

fn execute_inner<B, Prepare>(
    input: &JobInput,
    backend: &mut B,
    activity_current: &dyn Fn() -> bool,
    prepare: Prepare,
) -> Result<Option<PreparedText>, JobError>
where
    B: SelectionBackend,
    Prepare: FnOnce(&str) -> Result<PreparedText, PreparationError>,
{
    check_active(&input.cancelled, input.deadline, activity_current)?;
    let captured = backend.capture(
        input.target,
        &input.cancelled,
        input.deadline,
        activity_current,
    )?;
    check_active(&input.cancelled, input.deadline, activity_current)?;

    let converted = match input.kind {
        ConversionKind::CodesToText => codes_to_text(&input.dictionary, &captured.text),
        ConversionKind::TextToCodes => text_to_codes(&input.dictionary, &captured.text),
    };
    let converted = match input.script {
        OutputScript::Traditional => converted,
        OutputScript::Simplified => traditional_to_simplified(&converted),
    };
    check_active(&input.cancelled, input.deadline, activity_current)?;
    if converted.is_empty() {
        input.cancelled.store(true, Ordering::Release);
        return Ok(None);
    }

    let prepared = prepare(&converted).map_err(JobError::Preparation)?;
    check_active(&input.cancelled, input.deadline, activity_current)?;
    backend.validate(
        &captured.snapshot,
        &input.cancelled,
        input.deadline,
        activity_current,
    )?;
    check_active(&input.cancelled, input.deadline, activity_current)?;
    Ok(Some(prepared))
}

fn worker_loop(receiver: Receiver<WorkerRequest>, shutdown: Arc<AtomicBool>) {
    dispatch_loop(
        receiver,
        &shutdown,
        |queued| {
            let cancelled = Arc::clone(&queued.request.input.cancelled);
            let request = queued.request;
            let completion = execute_with(
                request.input,
                &mut WindowsSelectionBackend,
                || request.mouse.is_current(),
                prepare_text,
            );
            if queued.reply_sender.send(completion).is_err() {
                cancelled.store(true, Ordering::Release);
            }
        },
        |queued| {
            queued
                .request
                .input
                .cancelled
                .store(true, Ordering::Release)
        },
    );
}

fn dispatch_loop<T>(
    receiver: Receiver<T>,
    shutdown: &AtomicBool,
    mut execute: impl FnMut(T),
    mut discard: impl FnMut(T),
) {
    loop {
        if shutdown.load(Ordering::Acquire) {
            while let Ok(item) = receiver.try_recv() {
                discard(item);
            }
            return;
        }

        match receiver.recv() {
            Ok(item) if shutdown.load(Ordering::Acquire) => {
                discard(item);
                while let Ok(item) = receiver.try_recv() {
                    discard(item);
                }
                return;
            }
            Ok(item) => execute(item),
            Err(_) => return,
        }
    }
}

fn request_shutdown(shutdown: &AtomicBool) {
    shutdown.store(true, Ordering::Release);
}

fn try_enqueue<T>(sender: &SyncSender<T>, value: T) -> Result<(), SubmitError> {
    sender.try_send(value).map_err(|error| match error {
        TrySendError::Full(_) => SubmitError::Busy,
        TrySendError::Disconnected(_) => SubmitError::Unavailable,
    })
}
