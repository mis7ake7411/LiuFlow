use std::{
    cell::RefCell,
    ptr::null,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use windows_sys::Win32::{
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1, VK_XBUTTON2,
        },
        WindowsAndMessaging::{
            CallNextHookEx, GetMessageW, HHOOK, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW,
            SetWindowsHookExW, UnhookWindowsHookEx, WH_MOUSE_LL, WM_LBUTTONDOWN, WM_LBUTTONUP,
            WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEWHEEL, WM_QUIT, WM_RBUTTONDOWN,
            WM_RBUTTONUP, WM_XBUTTONDOWN, WM_XBUTTONUP,
        },
    },
};

use super::compatibility;

const START_TIMEOUT: Duration = Duration::from_millis(500);
const STOP_TIMEOUT: Duration = Duration::from_millis(500);
const MOUSE_BUTTONS: [i32; 5] = [
    VK_LBUTTON as i32,
    VK_RBUTTON as i32,
    VK_MBUTTON as i32,
    VK_XBUTTON1 as i32,
    VK_XBUTTON2 as i32,
];

thread_local! {
    static CALLBACK_OBSERVER: RefCell<Option<Arc<SharedState>>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::platform::windows) enum GuardError {
    ThreadSpawnFailed,
    HookInstallFailed,
    StartupFailed,
    StartupCancelled,
    StartupTimedOut,
    StopTimedOut,
    WorkerStoppedUnexpectedly,
    WorkerPanicked,
    MessagePumpFailed,
    UnhookFailed,
}

pub(in crate::platform::windows) struct MouseGuard {
    state: Arc<SharedState>,
    completion: Receiver<Result<(), GuardError>>,
    worker: Option<JoinHandle<()>>,
    explicit_stop: bool,
}

impl MouseGuard {
    pub(in crate::platform::windows) fn start() -> Result<Self, GuardError> {
        let state = Arc::new(SharedState::new());
        let worker_state = Arc::clone(&state);
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let (completion_tx, completion_rx) = mpsc::sync_channel(1);
        let mut worker = Some(
            thread::Builder::new()
                .name("liuflow-mouse-guard".to_owned())
                .spawn(move || {
                    mouse_guard_thread(worker_state, ready_tx, completion_tx);
                })
                .map_err(|_| {
                    compatibility::set_enabled(false);
                    GuardError::ThreadSpawnFailed
                })?,
        );

        match ready_rx.recv_timeout(START_TIMEOUT) {
            Ok(Ok(())) => Ok(Self {
                state,
                completion: completion_rx,
                worker,
                explicit_stop: false,
            }),
            Ok(Err(error)) => Err(fail_start(error, &state, &completion_rx, &mut worker)),
            Err(RecvTimeoutError::Timeout) => Err(fail_start(
                GuardError::StartupTimedOut,
                &state,
                &completion_rx,
                &mut worker,
            )),
            Err(RecvTimeoutError::Disconnected) => Err(fail_start(
                GuardError::WorkerStoppedUnexpectedly,
                &state,
                &completion_rx,
                &mut worker,
            )),
        }
    }

    pub(in crate::platform::windows) fn capture_stamp(&self) -> Option<MouseStamp> {
        self.state
            .capture_stamp_with(|key| unsafe { GetAsyncKeyState(key) < 0 })
    }

    pub(in crate::platform::windows) fn is_healthy(&self) -> bool {
        self.state.is_healthy()
    }

    pub(in crate::platform::windows) fn stop(mut self) -> Result<(), GuardError> {
        self.explicit_stop = true;
        self.stop_inner()
    }

    fn stop_inner(&mut self) -> Result<(), GuardError> {
        compatibility::set_enabled(false);
        begin_stop(&self.state, post_quit_message);
        await_worker(&self.completion, &mut self.worker)
    }
}

impl Drop for MouseGuard {
    fn drop(&mut self) {
        if !self.explicit_stop {
            let _ = self.stop_inner();
        }
    }
}

#[derive(Clone)]
pub(in crate::platform::windows) struct MouseStamp {
    state: Arc<SharedState>,
    epoch: u64,
}

impl MouseStamp {
    pub(in crate::platform::windows) fn is_current(&self) -> bool {
        self.state.active.load(Ordering::Acquire)
            && self.state.epoch.load(Ordering::Acquire) == self.epoch
            && self.state.active.load(Ordering::Acquire)
    }
}

struct SharedState {
    epoch: AtomicU64,
    active: AtomicBool,
    stop_requested: AtomicBool,
    thread_id: AtomicU32,
}

impl SharedState {
    fn new() -> Self {
        Self {
            epoch: AtomicU64::new(0),
            active: AtomicBool::new(false),
            stop_requested: AtomicBool::new(false),
            thread_id: AtomicU32::new(0),
        }
    }

    fn activate(&self) {
        self.active.store(true, Ordering::Release);
    }

    fn invalidate(&self) {
        self.active.store(false, Ordering::Release);
        self.stop_requested.store(true, Ordering::Release);
    }

    fn should_continue_startup(&self) -> bool {
        !self.stop_requested.load(Ordering::Acquire)
    }

    fn is_healthy(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    fn record_activity(&self) {
        if !self.active.load(Ordering::Acquire) {
            return;
        }
        let mut epoch = self.epoch.load(Ordering::Acquire);
        loop {
            let Some(next_epoch) = epoch.checked_add(1) else {
                self.active.store(false, Ordering::Release);
                return;
            };
            match self.epoch.compare_exchange_weak(
                epoch,
                next_epoch,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return,
                Err(observed_epoch) => epoch = observed_epoch,
            }
        }
    }

    fn capture_stamp_with(
        self: &Arc<Self>,
        mut button_is_down: impl FnMut(i32) -> bool,
    ) -> Option<MouseStamp> {
        if !self.active.load(Ordering::Acquire) {
            return None;
        }
        let epoch = self.epoch.load(Ordering::Acquire);
        if MOUSE_BUTTONS.into_iter().any(&mut button_is_down) {
            return None;
        }
        if !self.active.load(Ordering::Acquire) || self.epoch.load(Ordering::Acquire) != epoch {
            return None;
        }
        Some(MouseStamp {
            state: Arc::clone(self),
            epoch,
        })
    }
}

struct ThreadObserverBinding;

impl ThreadObserverBinding {
    fn install(state: Arc<SharedState>) -> Self {
        CALLBACK_OBSERVER.with(|observer| {
            *observer.borrow_mut() = Some(state);
        });
        Self
    }
}

impl Drop for ThreadObserverBinding {
    fn drop(&mut self) {
        CALLBACK_OBSERVER.with(|observer| {
            *observer.borrow_mut() = None;
        });
    }
}

struct WorkerExitInvalidation(Arc<SharedState>);

impl WorkerExitInvalidation {
    fn new(state: Arc<SharedState>) -> Self {
        Self(state)
    }
}

impl Drop for WorkerExitInvalidation {
    fn drop(&mut self) {
        self.0.invalidate();
    }
}

struct CompatibilitySessionInvalidation;

impl Drop for CompatibilitySessionInvalidation {
    fn drop(&mut self) {
        compatibility::set_enabled(false);
    }
}

struct InstalledHook(HHOOK);

impl InstalledHook {
    fn unhook(&mut self) -> Result<(), GuardError> {
        if self.0 == 0 {
            return Ok(());
        }
        let hook = std::mem::replace(&mut self.0, 0);
        if unsafe { UnhookWindowsHookEx(hook) } != 0 {
            Ok(())
        } else {
            Err(GuardError::UnhookFailed)
        }
    }
}

impl Drop for InstalledHook {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { UnhookWindowsHookEx(self.0) };
        }
    }
}

fn mouse_guard_thread(
    state: Arc<SharedState>,
    ready: SyncSender<Result<(), GuardError>>,
    completion: SyncSender<Result<(), GuardError>>,
) {
    let _compatibility_session_invalidation = CompatibilitySessionInvalidation;
    let _exit_invalidation = WorkerExitInvalidation::new(Arc::clone(&state));
    let mut message = unsafe { std::mem::zeroed::<MSG>() };
    unsafe { PeekMessageW(&mut message, 0, 0, 0, PM_NOREMOVE) };
    state
        .thread_id
        .store(unsafe { GetCurrentThreadId() }, Ordering::Release);

    if !state.should_continue_startup() {
        state.invalidate();
        let _ = ready.send(Err(GuardError::StartupCancelled));
        let _ = completion.send(Ok(()));
        return;
    }

    let observer_binding = ThreadObserverBinding::install(Arc::clone(&state));
    let module = unsafe { GetModuleHandleW(null()) };
    let hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(low_level_mouse_hook), module, 0) };
    if hook == 0 {
        state.invalidate();
        let error = GuardError::HookInstallFailed;
        let _ = ready.send(Err(error));
        drop(observer_binding);
        let _ = completion.send(Err(error));
        return;
    }

    let mut hook = InstalledHook(hook);
    if let Err(error) = complete_startup(&state, || ready.send(Ok(())).is_ok(), || hook.unhook()) {
        drop(observer_binding);
        let _ = completion.send(Err(error));
        return;
    }

    let pump_result = run_message_loop(&state, &mut message);
    state.invalidate();
    let cleanup_result = hook.unhook();
    drop(observer_binding);
    let result = match cleanup_result {
        Err(error) => Err(error),
        Ok(()) => pump_result,
    };
    let _ = completion.send(result);
}

fn run_message_loop(state: &SharedState, message: &mut MSG) -> Result<(), GuardError> {
    while !state.stop_requested.load(Ordering::Acquire) {
        match unsafe { GetMessageW(message, 0, 0, 0) } {
            -1 => return Err(GuardError::MessagePumpFailed),
            0 => return Ok(()),
            _ => {}
        }
    }
    Ok(())
}

fn record_mouse_activity() {
    compatibility::record_activity();
    let observer = CALLBACK_OBSERVER.with(|binding| binding.borrow().as_ref().map(Arc::clone));
    if let Some(observer) = observer {
        observer.record_activity();
    }
}

unsafe extern "system" fn low_level_mouse_hook(code: i32, wparam: usize, lparam: isize) -> isize {
    dispatch_mouse_callback(
        code,
        lparam != 0,
        wparam as u32,
        record_mouse_activity,
        || unsafe { CallNextHookEx(0, code, wparam, lparam) },
    )
}

fn is_mouse_activity(message: u32) -> bool {
    matches!(
        message,
        WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_RBUTTONDOWN
            | WM_RBUTTONUP
            | WM_MBUTTONDOWN
            | WM_MBUTTONUP
            | WM_XBUTTONDOWN
            | WM_XBUTTONUP
            | WM_MOUSEWHEEL
            | WM_MOUSEHWHEEL
    )
}

fn dispatch_mouse_callback<T>(
    code: i32,
    lparam_is_valid: bool,
    message: u32,
    observe: impl FnOnce(),
    call_next: impl FnOnce() -> T,
) -> T {
    if code >= 0 && lparam_is_valid && is_mouse_activity(message) {
        observe();
    }
    call_next()
}

fn complete_startup(
    state: &SharedState,
    publish_ready: impl FnOnce() -> bool,
    unhook: impl FnOnce() -> Result<(), GuardError>,
) -> Result<(), GuardError> {
    if !state.should_continue_startup() {
        state.invalidate();
        return unhook().and(Err(GuardError::StartupCancelled));
    }

    state.activate();
    if !publish_ready() {
        state.invalidate();
        return unhook().and(Err(GuardError::StartupFailed));
    }
    if !state.should_continue_startup() {
        state.invalidate();
        return unhook().and(Err(GuardError::StartupCancelled));
    }
    Ok(())
}

fn begin_stop(state: &SharedState, post_quit: impl FnOnce(u32) -> bool) -> bool {
    state.invalidate();
    let thread_id = state.thread_id.load(Ordering::Acquire);
    thread_id == 0 || post_quit(thread_id)
}

fn post_quit_message(thread_id: u32) -> bool {
    unsafe { PostThreadMessageW(thread_id, WM_QUIT, 0, 0) != 0 }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum WaitError {
    Timeout,
    Disconnected,
}

fn wait_for_worker(
    wait: impl FnOnce(Duration) -> Result<Result<(), GuardError>, WaitError>,
    join: impl FnOnce() -> bool,
) -> Result<(), GuardError> {
    let worker_result = match wait(STOP_TIMEOUT) {
        Ok(worker_result) => worker_result,
        Err(WaitError::Timeout) => return Err(GuardError::StopTimedOut),
        Err(WaitError::Disconnected) => Err(GuardError::WorkerStoppedUnexpectedly),
    };
    if !join() {
        return Err(GuardError::WorkerPanicked);
    }
    worker_result
}

fn await_worker(
    completion: &Receiver<Result<(), GuardError>>,
    worker: &mut Option<JoinHandle<()>>,
) -> Result<(), GuardError> {
    wait_for_worker(
        |timeout| match completion.recv_timeout(timeout) {
            Ok(result) => Ok(result),
            Err(RecvTimeoutError::Timeout) => Err(WaitError::Timeout),
            Err(RecvTimeoutError::Disconnected) => Err(WaitError::Disconnected),
        },
        || match worker.take() {
            Some(worker) => worker.join().is_ok(),
            None => true,
        },
    )
}

fn fail_start(
    startup_error: GuardError,
    state: &SharedState,
    completion: &Receiver<Result<(), GuardError>>,
    worker: &mut Option<JoinHandle<()>>,
) -> GuardError {
    begin_stop(state, post_quit_message);
    match await_worker(completion, worker) {
        Ok(()) => startup_error,
        Err(cleanup_error) => cleanup_error,
    }
}

#[cfg(test)]
mod tests;
