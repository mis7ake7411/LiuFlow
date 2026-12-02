use std::{
    ptr::null,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    thread,
    time::{Duration, Instant},
};

use windows_sys::Win32::{
    Foundation::{CloseHandle, GetLastError, HANDLE},
    System::Threading::{CreateEventW, SetEvent},
};

use crate::platform::windows::{
    input::focus::FocusTarget,
    send_text::{self, SendError, SendTimings},
};

use liuflow::core::exclusions::ExclusionRules;

pub(in crate::platform::windows) struct Request {
    pub(in crate::platform::windows) id: u64,
    pub(in crate::platform::windows) target: FocusTarget,
    pub(in crate::platform::windows) text: String,
    pub(in crate::platform::windows) rules: ExclusionRules,
    pub(in crate::platform::windows) cancelled: Arc<AtomicBool>,
    pub(in crate::platform::windows) enqueued_at: Option<Instant>,
    pub(in crate::platform::windows) diagnostic_session_id: Option<u64>,
    pub(in crate::platform::windows) diagnostic_process_ids: (Option<u32>, Option<u32>),
}

pub(in crate::platform::windows) struct Completion {
    pub(in crate::platform::windows) id: u64,
    pub(in crate::platform::windows) result: Result<(), SendError>,
    pub(in crate::platform::windows) timings: SendTimings,
    pub(in crate::platform::windows) queue_wait: Option<Duration>,
    pub(in crate::platform::windows) elapsed: Option<Duration>,
    pub(in crate::platform::windows) diagnostic_session_id: Option<u64>,
    pub(in crate::platform::windows) diagnostic_process_ids: (Option<u32>, Option<u32>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::platform::windows) enum StartError {
    WakeEvent(u32),
    Thread,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::platform::windows) enum SubmitError {
    Busy,
    Unavailable,
}

pub(in crate::platform::windows) struct Worker {
    sender: SyncSender<WorkerRequest>,
    shutdown: Arc<AtomicBool>,
    wake_event: Option<Arc<WakeEvent>>,
}

impl Worker {
    pub(in crate::platform::windows) fn start() -> Result<Self, StartError> {
        let wake_event = Arc::new(WakeEvent::create()?);
        let worker_wake_event = Arc::clone(&wake_event);
        Self::spawn(
            execute_request,
            move || {
                if worker_wake_event.signal() {
                    Ok(())
                } else {
                    Err(())
                }
            },
            Some(wake_event),
        )
    }

    fn spawn(
        execute: impl FnMut(Request, &AtomicBool) -> Completion + Send + 'static,
        wake: impl FnMut() -> Result<(), ()> + Send + 'static,
        wake_event: Option<Arc<WakeEvent>>,
    ) -> Result<Self, StartError> {
        let (sender, receiver) = mpsc::sync_channel(1);
        let shutdown = Arc::new(AtomicBool::new(false));
        let worker_shutdown = Arc::clone(&shutdown);
        thread::Builder::new()
            .name("liuflow-send-text".to_owned())
            .spawn(move || worker_loop(receiver, worker_shutdown, execute, wake))
            .map_err(|_| StartError::Thread)?;
        Ok(Self {
            sender,
            shutdown,
            wake_event,
        })
    }

    pub(in crate::platform::windows) fn submit(
        &self,
        request: Request,
    ) -> Result<Receiver<Completion>, SubmitError> {
        if self.shutdown.load(Ordering::Acquire) {
            request.cancelled.store(true, Ordering::Release);
            return Err(SubmitError::Unavailable);
        }

        let (reply_sender, reply_receiver) = mpsc::sync_channel(1);
        match self.sender.try_send(WorkerRequest {
            request,
            reply_sender,
        }) {
            Ok(()) => Ok(reply_receiver),
            Err(TrySendError::Full(request)) => {
                request.request.cancelled.store(true, Ordering::Release);
                Err(SubmitError::Busy)
            }
            Err(TrySendError::Disconnected(request)) => {
                request.request.cancelled.store(true, Ordering::Release);
                Err(SubmitError::Unavailable)
            }
        }
    }

    pub(in crate::platform::windows) fn wait_handle(&self) -> Option<HANDLE> {
        self.wake_event.as_ref().map(|event| event.handle)
    }

    pub(in crate::platform::windows) fn shutdown(&self) {
        self.shutdown.store(true, Ordering::Release);
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct WorkerRequest {
    request: Request,
    reply_sender: SyncSender<Completion>,
}

struct WakeEvent {
    handle: HANDLE,
}

impl WakeEvent {
    fn create() -> Result<Self, StartError> {
        let handle = unsafe { CreateEventW(null(), 0, 0, null()) };
        if handle == 0 {
            Err(StartError::WakeEvent(unsafe { GetLastError() }))
        } else {
            Ok(Self { handle })
        }
    }

    fn signal(&self) -> bool {
        unsafe { SetEvent(self.handle) != 0 }
    }
}

impl Drop for WakeEvent {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.handle) };
    }
}

fn worker_loop(
    receiver: Receiver<WorkerRequest>,
    shutdown: Arc<AtomicBool>,
    mut execute: impl FnMut(Request, &AtomicBool) -> Completion,
    mut wake: impl FnMut() -> Result<(), ()>,
) {
    while let Ok(queued) = receiver.recv() {
        if shutdown.load(Ordering::Acquire) {
            queued.request.cancelled.store(true, Ordering::Release);
            break;
        }

        let completion = execute(queued.request, &shutdown);
        if queued.reply_sender.send(completion).is_ok() && !shutdown.load(Ordering::Acquire) {
            let _wake_result = wake();
        }

        if shutdown.load(Ordering::Acquire) {
            break;
        }
    }
}

pub(in crate::platform::windows) fn execute_request(
    request: Request,
    shutdown: &AtomicBool,
) -> Completion {
    let queue_wait = match (request.diagnostic_session_id, request.enqueued_at) {
        (Some(_), Some(enqueued_at)) => Some(Instant::now().saturating_duration_since(enqueued_at)),
        _ => None,
    };
    let started = request.diagnostic_session_id.map(|_| Instant::now());
    let mut timings = SendTimings::default();
    let result = send_text::send_text_cancellable(
        request.target,
        &request.text,
        &request.rules,
        &request.cancelled,
        shutdown,
        started.map(|_| &mut timings),
    );
    Completion {
        id: request.id,
        result,
        timings,
        queue_wait,
        elapsed: started.map(|started| started.elapsed()),
        diagnostic_session_id: request.diagnostic_session_id,
        diagnostic_process_ids: request.diagnostic_process_ids,
    }
}

#[cfg(test)]
mod tests;
