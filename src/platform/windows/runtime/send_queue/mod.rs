use super::super::{
    commit_queue::DiagnosticEnqueueTiming,
    diagnostics::{self, Event},
    send_text::{PreparationError, SendError, worker},
};
use super::{
    Command, ExclusionDecision, FocusTarget, HWND, RUNTIME, Runtime, apply_exclusion_decision,
    exclusion_status, refresh_window, run_selected_command, selected_text,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{Receiver, TryRecvError},
};
#[derive(Default)]
pub(super) struct State {
    pub(super) worker: Option<worker::Worker>,
    active: Option<ActiveSend>,
    next_id: u64,
    batch_anchor: Option<DiagnosticEnqueueTiming>,
    pub(super) queued_status: Option<String>,
    deferred_selection: Option<(HWND, Command, usize)>,
}

struct ActiveSend {
    id: u64,
    target: FocusTarget,
    cancelled: Arc<AtomicBool>,
    receiver: Receiver<worker::Completion>,
}

impl State {
    pub(super) fn is_active(&self) -> bool {
        self.active.is_some()
    }

    pub(super) fn retain_target(&self, keep: impl FnOnce(FocusTarget) -> bool) -> bool {
        self.active.as_ref().is_some_and(|active| {
            !keep(active.target) && !active.cancelled.swap(true, Ordering::AcqRel)
        })
    }

    pub(super) fn clear(&mut self) {
        self.retain_target(|_| false);
        self.deferred_selection = None;
        self.batch_anchor = None;
        self.queued_status = None;
    }
}

pub(super) fn defer_selection(
    runtime: &mut Runtime,
    window: HWND,
    command: Command,
    id: usize,
) -> bool {
    if !runtime.send_queue.is_active() && runtime.pending_commits.is_empty() {
        return false;
    }
    if runtime.selected_text.submission_readiness(id, command)
        == selected_text::SubmissionReadiness::Ready
    {
        runtime.send_queue.deferred_selection = Some((window, command, id));
        return true;
    }
    false
}

fn resume_selection() {
    let deferred = RUNTIME.with_borrow_mut(|slot| {
        let runtime = slot.as_mut()?;
        let (_, command, id) = runtime.send_queue.deferred_selection?;
        if (runtime.send_queue.is_active() || !runtime.pending_commits.is_empty())
            && runtime.selected_text.submission_readiness(id, command)
                == selected_text::SubmissionReadiness::Ready
        {
            return None;
        }
        runtime.send_queue.deferred_selection.take()
    });
    if let Some((window, command, id)) = deferred {
        run_selected_command(window, command, id);
    }
}

fn next_request(runtime: &mut Runtime) -> Option<worker::Request> {
    let (pending, enqueued) = runtime.pending_commits.pop_front_with_diagnostic_timing()?;
    let session = runtime
        .active_diagnostics()
        .map(diagnostics::Session::session_id);
    if let Some(timing) = enqueued {
        include_diagnostic_batch_anchor(&mut runtime.send_queue.batch_anchor, timing, session);
    }
    runtime.send_queue.next_id = runtime.send_queue.next_id.wrapping_add(1);
    Some(worker::Request {
        id: runtime.send_queue.next_id,
        target: pending.target,
        text: pending.text,
        rules: runtime.exclusion_rules.clone(),
        cancelled: Arc::new(AtomicBool::new(false)),
        enqueued_at: enqueued
            .filter(|t| Some(t.session_id) == session)
            .map(|t| t.enqueued_at),
        diagnostic_session_id: session,
        diagnostic_process_ids: session
            .map(|_| pending.target.diagnostic_process_ids())
            .unwrap_or_default(),
    })
}

fn record_completion(runtime: &Runtime, completion: &worker::Completion) {
    let Some(session) = runtime
        .active_diagnostics()
        .filter(|s| Some(s.session_id()) == completion.diagnostic_session_id)
    else {
        return;
    };
    let (foreground, focus) = completion.diagnostic_process_ids;
    for (event, duration) in [
        (Event::SendQueueWait, completion.queue_wait),
        (Event::SendPreparation, completion.timings.preparation),
        (Event::SendGuard, completion.timings.guard),
        (Event::SendInput, completion.timings.send_input),
        (
            Event::Send(diagnostics::instrumentation::send_state(&completion.result)),
            completion.elapsed,
        ),
    ] {
        if let Some(duration) = duration {
            session.observe(event, foreground, focus, duration);
        }
    }
}

fn finish(runtime: &mut Runtime, completion: worker::Completion, obsolete: bool) {
    record_completion(runtime, &completion);
    if obsolete {
        return;
    }
    let status = match completion.result {
        Ok(()) => "文字已送出。".to_owned(),
        Err(SendError::Preparation(PreparationError::TooLarge)) => {
            "文字內容過長，無法送出。".to_owned()
        }
        Err(SendError::Preparation(PreparationError::AllocationFailed)) => {
            "記憶體不足，無法準備文字輸入。".to_owned()
        }
        Err(SendError::Cancelled) => "目標內容已變更，文字未送出。".to_owned(),
        Err(SendError::Partial(count, expected)) => {
            format!("送字結果不完整（{count}/{expected} 個輸入事件）；未自動重送。")
        }
        Err(SendError::StaleTarget) => "送字前焦點已變更，已取消且未重送。".to_owned(),
        Err(error @ (SendError::Excluded(_) | SendError::ExclusionUnavailable)) => {
            let decision = match error {
                SendError::Excluded(reason) => ExclusionDecision::Excluded(reason),
                _ => ExclusionDecision::Unavailable,
            };
            apply_exclusion_decision(runtime, decision);
            runtime.status = exclusion_status(decision);
            return;
        }
    };
    if runtime.send_queue.queued_status.as_deref() == Some(&runtime.status)
        || runtime.pending_commit_warning.as_deref() == Some(&runtime.status)
    {
        runtime.status = commit_batch_status(status, runtime.pending_commit_warning.clone());
        runtime.send_queue.queued_status = Some(runtime.status.clone());
    }
}

// The UI owns the FIFO and only hands off one item. Clearing the queue can cancel a
// job at the final input guard without allowing its late reply to mutate newer work.
fn poll_active(runtime: &mut Runtime) -> bool {
    let Some(active) = runtime.send_queue.active.as_ref() else {
        return false;
    };
    let received = active.receiver.try_recv();
    if matches!(received, Err(TryRecvError::Empty)) {
        return false;
    }
    let active = runtime.send_queue.active.take().unwrap();
    let obsolete = active.cancelled.load(Ordering::Acquire);
    match received {
        Ok(completion) if completion.id == active.id => finish(runtime, completion, obsolete),
        _ if !obsolete => runtime.status = "送字背景工作已中斷；未自動重送。".to_owned(),
        _ => {}
    }
    true
}

pub(super) fn submit_pending() {
    let mut processed = RUNTIME.with_borrow_mut(|slot| slot.as_mut().is_some_and(poll_active));
    loop {
        let request = RUNTIME.with_borrow_mut(|slot| {
            let runtime = slot.as_mut()?;
            if runtime.send_queue.is_active() {
                return None;
            }
            next_request(runtime)
        });
        let Some(request) = request else { break };
        processed = true;
        if request.target.process_id == std::process::id() {
            // The dictionary editor's focus permit belongs to its UI thread.
            let completion = worker::execute_request(request, &AtomicBool::new(false));
            RUNTIME.with_borrow_mut(|slot| {
                if let Some(runtime) = slot.as_mut() {
                    finish(runtime, completion, false);
                }
            });
            continue;
        }
        RUNTIME.with_borrow_mut(|slot| {
            let Some(runtime) = slot.as_mut() else { return };
            let (id, target, cancelled) =
                (request.id, request.target, Arc::clone(&request.cancelled));
            let sent = runtime
                .send_queue
                .worker
                .as_ref()
                .ok_or(worker::SubmitError::Unavailable)
                .and_then(|worker| worker.submit(request));
            match sent {
                Ok(receiver) => {
                    runtime.send_queue.active = Some(ActiveSend {
                        id,
                        target,
                        cancelled,
                        receiver,
                    })
                }
                Err(_) => runtime.status = "無法排入背景送字；這筆文字未重送。".to_owned(),
            }
        });
    }
    let active =
        RUNTIME.with_borrow(|slot| slot.as_ref().is_some_and(|r| r.send_queue.is_active()));
    if processed && !active {
        let anchor = RUNTIME.with_borrow_mut(|slot| {
            let runtime = slot.as_mut()?;
            runtime.pending_commit_warning = None;
            runtime.send_queue.queued_status = None;
            runtime.send_queue.batch_anchor.take()
        });
        refresh_window();
        if let Some(anchor) = anchor {
            RUNTIME.with_borrow(|slot| {
                if let Some(session) = slot
                    .as_ref()
                    .and_then(Runtime::active_diagnostics)
                    .filter(|s| s.session_id() == anchor.session_id)
                {
                    session.observe(
                        Event::SendBatchCandidateRefreshReturn,
                        None,
                        None,
                        anchor.enqueued_at.elapsed(),
                    );
                }
            });
        }
    }
    resume_selection();
}

fn commit_batch_status(final_status: String, warning: Option<String>) -> String {
    warning.unwrap_or(final_status)
}

fn include_diagnostic_batch_anchor(
    anchor: &mut Option<DiagnosticEnqueueTiming>,
    enqueued_at: DiagnosticEnqueueTiming,
    active_session_id: Option<u64>,
) {
    if active_session_id != Some(enqueued_at.session_id) {
        return;
    }

    if !matches!(anchor, Some(anchor) if anchor.session_id == enqueued_at.session_id) {
        *anchor = Some(enqueued_at);
    }
}

#[cfg(test)]
mod tests;
