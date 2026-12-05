#[cfg(test)]
mod tests;

use std::sync::{
    Arc,
    atomic::Ordering,
    mpsc::{Receiver, TryRecvError},
};
use std::time::Instant;

use windows_sys::Win32::Foundation::LPARAM;

use liuflow::core::{
    dictionary::Dictionary,
    engine::{Command, OutputScript},
};

use crate::platform::windows::{
    input::{
        focus::FocusTarget,
        mouse_guard::{MouseGuard, MouseStamp},
    },
    selection::{
        jobs::{self, Completion, ConversionKind, JobInput, SubmitError, Worker},
        operation_gate::{OperationGate, Stage, Ticket},
    },
    send_text::{PreparedText, SendError},
};

const OPERATION_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

pub(in crate::platform::windows) struct State {
    gate: OperationGate,
    pending: Option<PendingOperation>,
    worker: Option<Worker>,
    worker_start_attempted: bool,
    mouse_guard: Option<MouseGuard>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            gate: OperationGate::default(),
            pending: None,
            worker: None,
            worker_start_attempted: false,
            mouse_guard: None,
        }
    }
}

struct PendingOperation {
    ticket: Ticket,
    command: Command,
    target: FocusTarget,
    dictionary: Arc<Dictionary>,
    script: OutputScript,
    mouse: Option<MouseStamp>,
    receiver: Option<Receiver<Completion>>,
}

pub(in crate::platform::windows) struct CommitTask {
    pub(in crate::platform::windows) id: usize,
    pub(in crate::platform::windows) target: FocusTarget,
    pub(in crate::platform::windows) prepared: PreparedText,
    pub(in crate::platform::windows) mouse: Option<MouseStamp>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::platform::windows) enum CompletionStatus {
    NoResult,
    NoSelection,
    Cancelled,
    Expired,
    Unavailable,
    NotWritable,
    UnsupportedSelection,
    Changed,
    PreparationFailed,
    Disconnected,
}

pub(in crate::platform::windows) enum CompletionAction {
    Pending,
    Ignored,
    Finished(CompletionStatus),
    Commit(CommitTask),
}

pub(in crate::platform::windows) enum SubmissionResult {
    Started,
    AlreadyStarted,
    Stale,
    Expired,
    Failed(SubmitError),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::platform::windows) enum SubmissionReadiness {
    Ready,
    AlreadyStarted,
    Stale,
    Expired,
}

enum SubmissionPhase<'a> {
    Stale,
    Queued(&'a PendingOperation),
    Started,
}

pub(in crate::platform::windows) fn conversion_kind(command: Command) -> Option<ConversionKind> {
    match command {
        Command::SelectedCodesToText => Some(ConversionKind::CodesToText),
        Command::SelectedTextToCodes => Some(ConversionKind::TextToCodes),
        _ => None,
    }
}

pub(in crate::platform::windows) fn encode_operation_id(id: usize) -> Option<LPARAM> {
    (id != 0).then_some(id as LPARAM)
}

pub(in crate::platform::windows) fn decode_operation_id(parameter: LPARAM) -> Option<usize> {
    (parameter != 0).then_some(parameter as usize)
}

fn job_input(pending: &PendingOperation) -> Option<JobInput> {
    Some(JobInput {
        id: pending.ticket.id(),
        target: pending.target,
        dictionary: Arc::clone(&pending.dictionary),
        kind: conversion_kind(pending.command)?,
        script: pending.script,
        cancelled: pending.ticket.cancelled(),
        deadline: pending.ticket.deadline(),
    })
}

impl State {
    pub(in crate::platform::windows) fn start_worker(&mut self) -> Result<(), SubmitError> {
        if self.worker_start_attempted {
            return if self.worker.is_some() {
                Ok(())
            } else {
                Err(SubmitError::Unavailable)
            };
        }
        self.worker_start_attempted = true;
        self.worker = Some(Worker::start()?);
        Ok(())
    }

    pub(in crate::platform::windows) fn worker_available(&self) -> bool {
        self.worker.is_some()
    }

    pub(in crate::platform::windows) fn submission_readiness(
        &self,
        id: usize,
        command: Command,
    ) -> SubmissionReadiness {
        match self.submission_phase(id, command) {
            SubmissionPhase::Stale => return SubmissionReadiness::Stale,
            SubmissionPhase::Started => return SubmissionReadiness::AlreadyStarted,
            SubmissionPhase::Queued(pending) => {
                if pending.ticket.cancelled().load(Ordering::Acquire) {
                    return SubmissionReadiness::Stale;
                }
                if Instant::now() >= pending.ticket.deadline() {
                    return SubmissionReadiness::Expired;
                }
                return SubmissionReadiness::Ready;
            }
        }
    }

    fn submission_phase(&self, id: usize, command: Command) -> SubmissionPhase<'_> {
        let Some(pending) = self.pending.as_ref() else {
            return SubmissionPhase::Stale;
        };
        if pending.ticket.id() != id || pending.command != command {
            return SubmissionPhase::Stale;
        }
        match self.gate.stage(id) {
            Some(Stage::Queued) => SubmissionPhase::Queued(pending),
            Some(Stage::Running | Stage::Committing) => SubmissionPhase::Started,
            None => SubmissionPhase::Stale,
        }
    }

    pub(in crate::platform::windows) fn capture_mouse_stamp(&self) -> Option<MouseStamp> {
        self.mouse_guard
            .as_ref()
            .and_then(MouseGuard::capture_stamp)
    }

    pub(in crate::platform::windows) fn mouse_observer_is_healthy(&self) -> bool {
        self.mouse_guard
            .as_ref()
            .is_some_and(MouseGuard::is_healthy)
    }

    pub(in crate::platform::windows) fn start_mouse_guard(
        &mut self,
    ) -> Result<(), crate::platform::windows::input::mouse_guard::GuardError> {
        if self.mouse_guard.is_some() {
            return Ok(());
        }
        self.mouse_guard = Some(MouseGuard::start()?);
        Ok(())
    }

    pub(in crate::platform::windows) fn stop_mouse_guard(
        &mut self,
    ) -> Option<crate::platform::windows::input::mouse_guard::GuardError> {
        self.cancel();
        self.mouse_guard.take().and_then(|guard| guard.stop().err())
    }

    pub(in crate::platform::windows) fn cancel(&mut self) {
        let _ = self.gate.cancel();
        self.pending = None;
    }

    pub(in crate::platform::windows) fn cancel_for_focus_event(&mut self, event_time: u32) -> bool {
        let cancelled = self.gate.cancel_for_focus_event(event_time);
        if cancelled {
            self.pending = None;
        }
        cancelled
    }

    pub(in crate::platform::windows) fn begin(
        &mut self,
        command: Command,
        event_time: u32,
        target: Option<FocusTarget>,
        dictionary: Arc<Dictionary>,
        script: OutputScript,
    ) -> Result<usize, StartError> {
        self.cancel();
        if conversion_kind(command).is_none() {
            return Err(StartError::UnsupportedCommand);
        }
        if target.is_some_and(|target| target.compatibility_epoch().is_some()) {
            return Err(StartError::CompatibilityTarget);
        }
        if self.worker.is_none() {
            return Err(StartError::WorkerUnavailable);
        }
        let Some(target) = target else {
            return Err(StartError::MissingTarget);
        };
        let mouse = self
            .capture_mouse_stamp()
            .ok_or(StartError::MouseUnavailable)?;
        let deadline = Instant::now()
            .checked_add(OPERATION_TIMEOUT)
            .ok_or(StartError::DeadlineUnavailable)?;
        let ticket = self
            .gate
            .begin(event_time, deadline)
            .map_err(|_| StartError::CounterExhausted)?;
        let id = ticket.id();
        self.pending = Some(PendingOperation {
            ticket,
            command,
            target,
            dictionary,
            script,
            mouse: Some(mouse),
            receiver: None,
        });
        Ok(id)
    }

    pub(in crate::platform::windows) fn submit(
        &mut self,
        id: usize,
        command: Command,
    ) -> SubmissionResult {
        match self.submission_phase(id, command) {
            SubmissionPhase::Stale => return SubmissionResult::Stale,
            SubmissionPhase::Started => return SubmissionResult::AlreadyStarted,
            SubmissionPhase::Queued(_) => {}
        }
        if !self.gate.mark_running(id) {
            let _ = self.finish_matching(id);
            return SubmissionResult::Expired;
        }
        let Some(input) = self.pending.as_ref().and_then(job_input) else {
            let _ = self.finish_matching(id);
            return SubmissionResult::Failed(SubmitError::Unavailable);
        };
        let Some(mouse) = self
            .pending
            .as_ref()
            .and_then(|pending| pending.mouse.clone())
        else {
            let _ = self.finish_matching(id);
            return SubmissionResult::Failed(SubmitError::Unavailable);
        };
        let Some(worker) = self.worker.as_ref() else {
            let _ = self.finish_matching(id);
            return SubmissionResult::Failed(SubmitError::Unavailable);
        };
        match worker.submit(jobs::Request { input, mouse }) {
            Ok(receiver) => {
                if let Some(pending) = self
                    .pending
                    .as_mut()
                    .filter(|pending| pending.ticket.id() == id)
                {
                    pending.receiver = Some(receiver);
                    SubmissionResult::Started
                } else {
                    SubmissionResult::Stale
                }
            }
            Err(error) => {
                let _ = self.finish_matching(id);
                SubmissionResult::Failed(error)
            }
        }
    }

    pub(in crate::platform::windows) fn poll(&mut self) -> CompletionAction {
        let Some(pending) = self.pending.as_ref() else {
            return CompletionAction::Ignored;
        };
        let id = pending.ticket.id();
        let deadline = pending.ticket.deadline();
        let Some(receiver) = pending.receiver.as_ref() else {
            return CompletionAction::Ignored;
        };
        match receiver.try_recv() {
            Ok(completion) => {
                let activity_current = self
                    .pending
                    .as_ref()
                    .and_then(|pending| pending.mouse.as_ref())
                    .is_some_and(MouseStamp::is_current);
                self.handle_completion(completion, activity_current)
            }
            Err(TryRecvError::Empty) if Instant::now() < deadline => CompletionAction::Pending,
            Err(TryRecvError::Empty) => {
                let _ = self.finish_matching(id);
                CompletionAction::Finished(CompletionStatus::Expired)
            }
            Err(TryRecvError::Disconnected) => {
                let _ = self.finish_matching(id);
                CompletionAction::Finished(CompletionStatus::Disconnected)
            }
        }
    }

    fn handle_completion(
        &mut self,
        completion: Completion,
        activity_current: bool,
    ) -> CompletionAction {
        let Some(pending) = self.pending.as_ref() else {
            return CompletionAction::Ignored;
        };
        let id = pending.ticket.id();
        if completion.id != id || self.gate.stage(id) != Some(Stage::Running) {
            return CompletionAction::Ignored;
        }

        match completion.result {
            Err(error) => {
                let status = job_error_status(error);
                let _ = self.finish_matching(id);
                CompletionAction::Finished(status)
            }
            Ok(None) => {
                let _ = self.finish_matching(id);
                CompletionAction::Finished(CompletionStatus::NoResult)
            }
            Ok(Some(prepared)) => {
                if !activity_current {
                    let _ = self.finish_matching(id);
                    return CompletionAction::Finished(CompletionStatus::Changed);
                }
                if !self.gate.claim_commit(id, true) {
                    let status = self
                        .pending
                        .as_ref()
                        .filter(|pending| pending.ticket.cancelled().load(Ordering::Acquire))
                        .map_or(CompletionStatus::Expired, |_| CompletionStatus::Cancelled);
                    let _ = self.finish_matching(id);
                    return CompletionAction::Finished(status);
                }
                let pending = self
                    .pending
                    .as_mut()
                    .expect("matching operation is present");
                pending.receiver = None;
                CompletionAction::Commit(CommitTask {
                    id,
                    target: pending.target,
                    prepared,
                    mouse: pending.mouse.clone(),
                })
            }
        }
    }

    pub(in crate::platform::windows) fn timer_needed(&self) -> bool {
        self.pending.as_ref().is_some_and(|pending| {
            self.gate.active_id() == Some(pending.ticket.id()) && pending.receiver.is_some()
        })
    }

    pub(in crate::platform::windows) fn gate_is_committing(
        &self,
        id: usize,
        activity_current: bool,
    ) -> bool {
        self.gate.is_committing(id, activity_current)
    }

    pub(in crate::platform::windows) fn finish_matching(&mut self, id: usize) -> bool {
        let finished = self.gate.finish(id);
        if finished {
            if self
                .pending
                .as_ref()
                .is_some_and(|pending| pending.ticket.id() == id)
            {
                self.pending = None;
            }
        }
        finished
    }

    pub(in crate::platform::windows) fn cancel_matching(&mut self, id: usize) -> bool {
        if self.gate.active_id() != Some(id) {
            return false;
        }
        let cancelled = self.gate.cancel();
        if cancelled
            && self
                .pending
                .as_ref()
                .is_some_and(|pending| pending.ticket.id() == id)
        {
            self.pending = None;
        }
        cancelled
    }
}

pub(in crate::platform::windows) fn send_commit_with(
    task: &CommitTask,
    rules: &liuflow::core::exclusions::ExclusionRules,
    mut is_committing: impl FnMut(usize, bool) -> bool,
    mouse_is_current: impl Fn() -> bool,
    send: impl FnOnce(
        FocusTarget,
        &PreparedText,
        &liuflow::core::exclusions::ExclusionRules,
        &mut dyn FnMut() -> bool,
    ) -> Result<(), SendError>,
) -> Result<(), SendError> {
    let mut still_current = || is_committing(task.id, mouse_is_current());
    send(task.target, &task.prepared, rules, &mut still_current)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::platform::windows) enum StartError {
    UnsupportedCommand,
    CompatibilityTarget,
    WorkerUnavailable,
    MissingTarget,
    MouseUnavailable,
    DeadlineUnavailable,
    CounterExhausted,
}

impl StartError {
    pub(in crate::platform::windows) fn message(self) -> &'static str {
        match self {
            Self::UnsupportedCommand => "無法辨識選取轉換命令；命令文字未送出。",
            Self::CompatibilityTarget => "相容輸入模式不支援選取轉換；未送出文字。",
            Self::WorkerUnavailable => "選取轉換背景工作不可用；原文未變更。",
            Self::MissingTarget => "沒有可用的原欄位；選取文字未送出。",
            Self::MouseUnavailable => "無法確認目前選取狀態；選取文字未送出。",
            Self::DeadlineUnavailable => "選取轉換無法建立有效期限；原文未變更。",
            Self::CounterExhausted => "選取轉換序號已耗盡；原文未變更。",
        }
    }
}

pub(in crate::platform::windows) fn message_error(error: CompletionStatus) -> &'static str {
    match error {
        CompletionStatus::NoResult => "轉換結果為空，原選取內容已保留。",
        CompletionStatus::NoSelection => "沒有可轉換的選取內容；原文未變更。",
        CompletionStatus::Cancelled => "選取轉換已取消，未送出結果。",
        CompletionStatus::Expired => "選取轉換逾時，未送出結果。",
        CompletionStatus::Unavailable => "選取轉換目前無法使用，原文未變更。",
        CompletionStatus::NotWritable => "目前欄位不支援安全取代；原文未變更。",
        CompletionStatus::UnsupportedSelection => "目前選取範圍不支援安全取代；原文未變更。",
        CompletionStatus::Changed => "原選取內容已變更，結果已取消。",
        CompletionStatus::PreparationFailed => "無法準備選取轉換文字；原文未變更。",
        CompletionStatus::Disconnected => "選取轉換背景工作已停止，未送出結果。",
    }
}

pub(in crate::platform::windows) fn submit_error(error: SubmitError) -> &'static str {
    match error {
        SubmitError::Busy => "選取轉換忙碌中，原文未變更。",
        SubmitError::Unavailable => "選取轉換背景工作不可用，原文未變更。",
    }
}

pub(in crate::platform::windows) fn send_error_message(error: &SendError) -> String {
    match error {
        SendError::Preparation(_) => "無法準備選取轉換文字。".to_owned(),
        SendError::Cancelled => "選取內容已變更，轉換結果未送出。".to_owned(),
        SendError::StaleTarget => "原欄位已變更，轉換結果未送出。".to_owned(),
        SendError::Excluded(_) => "目前欄位符合排除設定，轉換結果未送出。".to_owned(),
        SendError::ExclusionUnavailable => "無法確認欄位排除狀態，轉換結果未送出。".to_owned(),
        SendError::Partial(sent, expected) => {
            format!("送字結果不完整（{sent}/{expected} 個輸入事件）；未自動重送。")
        }
    }
}

fn job_error_status(error: jobs::JobError) -> CompletionStatus {
    match error {
        jobs::JobError::Cancelled => CompletionStatus::Cancelled,
        jobs::JobError::Expired => CompletionStatus::Expired,
        jobs::JobError::Unavailable => CompletionStatus::Unavailable,
        jobs::JobError::NoSelection => CompletionStatus::NoSelection,
        jobs::JobError::NotWritable => CompletionStatus::NotWritable,
        jobs::JobError::UnsupportedSelection => CompletionStatus::UnsupportedSelection,
        jobs::JobError::Changed => CompletionStatus::Changed,
        jobs::JobError::Preparation(error) => match error {
            crate::platform::windows::send_text::PreparationError::TooLarge
            | crate::platform::windows::send_text::PreparationError::AllocationFailed => {
                CompletionStatus::PreparationFailed
            }
        },
    }
}
