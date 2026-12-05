use liuflow::core::engine::Command;
use std::{
    cell::RefCell,
    sync::Arc,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

use liuflow::core::{dictionary::Dictionary, engine::OutputScript, exclusions::ExclusionRules};

use crate::platform::windows::{
    input::focus::FocusTarget,
    input::mouse_guard::MouseStamp,
    selection::jobs::{Completion, ConversionKind, JobError},
    send_text::{SendError, prepare_text},
};

use super::{
    CommitTask, CompletionAction, CompletionStatus, PendingOperation, State, SubmissionReadiness,
    SubmissionResult, conversion_kind, decode_operation_id, encode_operation_id, job_input,
    send_commit_with,
};

#[test]
fn mouse_observer_health_is_false_without_a_guard() {
    assert!(!State::default().mouse_observer_is_healthy());
}

impl State {
    pub(in crate::platform::windows) fn seed_test_operation(
        &mut self,
        command: Command,
    ) -> Arc<std::sync::atomic::AtomicBool> {
        let ticket = self
            .gate
            .begin(42, Instant::now() + std::time::Duration::from_secs(10))
            .expect("test operation id should be available");
        let cancelled = ticket.cancelled();
        self.pending = Some(PendingOperation {
            ticket,
            command,
            target: FocusTarget::win32(10, 11, 12),
            dictionary: Arc::new(
                Dictionary::from_json_str(r#"{"chardefs":{"a":["啊"]}}"#)
                    .expect("test dictionary should be valid"),
            ),
            script: OutputScript::Traditional,
            mouse: None,
            receiver: None,
        });
        cancelled
    }
}

#[test]
fn selected_commands_map_to_their_frozen_worker_kinds() {
    assert!(matches!(
        conversion_kind(Command::SelectedCodesToText),
        Some(ConversionKind::CodesToText)
    ));
    assert!(matches!(
        conversion_kind(Command::SelectedTextToCodes),
        Some(ConversionKind::TextToCodes)
    ));
}

#[test]
fn existing_commands_do_not_start_a_selection_job() {
    for command in [
        Command::About,
        Command::ShortWindow,
        Command::OpenCustomDictionary,
    ] {
        assert!(conversion_kind(command).is_none());
    }
}

#[test]
fn operation_ids_round_trip_through_nonzero_message_parameters() {
    for id in [
        1,
        2,
        8,
        9,
        10,
        isize::MAX as usize,
        isize::MAX as usize + 1,
        usize::MAX,
    ] {
        let parameter = encode_operation_id(id).expect("representable operation id");
        assert_ne!(parameter, 0);
        assert_eq!(decode_operation_id(parameter), Some(id));
    }
}

#[test]
fn manual_compatibility_target_is_rejected_before_worker_availability_check() {
    let mut state = State::default();

    let error = state
        .begin(
            Command::SelectedCodesToText,
            42,
            Some(FocusTarget::compatibility(1, 2, 3, 7)),
            dictionary(),
            OutputScript::Traditional,
        )
        .expect_err("manual compatibility target must reject selection conversion");

    assert_eq!(error, super::StartError::CompatibilityTarget);
}

#[test]
fn zero_is_reserved_and_high_bit_message_ids_preserve_their_bits() {
    assert_eq!(encode_operation_id(0), None);
    assert_eq!(decode_operation_id(0), None);
    assert_eq!(decode_operation_id(-1), Some(usize::MAX));
}

fn dictionary() -> Arc<Dictionary> {
    Arc::new(Dictionary::from_json_str(r#"{"chardefs":{"a":["啊"]}}"#).unwrap())
}

fn test_target() -> FocusTarget {
    FocusTarget::win32(10, 11, 12)
}

fn state_with_running_operation(command: Command) -> (State, usize) {
    let target = test_target();
    let dictionary = dictionary();
    let mut state = State::default();
    let ticket = state
        .gate
        .begin(42, Instant::now() + Duration::from_secs(10))
        .unwrap();
    assert!(state.gate.mark_running(ticket.id()));
    let id = ticket.id();
    state.pending = Some(PendingOperation {
        ticket,
        command,
        target,
        dictionary,
        script: OutputScript::Simplified,
        mouse: None,
        receiver: None,
    });
    (state, id)
}

fn state_with_queued_operation(
    command: Command,
    deadline: Instant,
) -> (State, usize, Arc<std::sync::atomic::AtomicBool>) {
    let mut state = State::default();
    let ticket = state.gate.begin(42, deadline).unwrap();
    let id = ticket.id();
    let cancelled = ticket.cancelled();
    state.pending = Some(PendingOperation {
        ticket,
        command,
        target: test_target(),
        dictionary: dictionary(),
        script: OutputScript::Traditional,
        mouse: None,
        receiver: None,
    });
    (state, id, cancelled)
}

fn prepared(text: &str) -> crate::platform::windows::send_text::PreparedText {
    prepare_text(text).unwrap()
}

#[test]
fn worker_input_uses_the_original_target_dictionary_kind_and_script_snapshot() {
    let target = test_target();
    let dictionary = dictionary();
    let mut state = State::default();
    let ticket = state
        .gate
        .begin(42, Instant::now() + Duration::from_secs(10))
        .unwrap();
    let pending = PendingOperation {
        ticket,
        command: Command::SelectedTextToCodes,
        target,
        dictionary: Arc::clone(&dictionary),
        script: OutputScript::Simplified,
        mouse: None,
        receiver: None,
    };

    let input = job_input(&pending).expect("queued operation should produce its worker input");

    assert_eq!(input.target, target);
    assert!(Arc::ptr_eq(&input.dictionary, &dictionary));
    assert!(matches!(input.kind, ConversionKind::TextToCodes));
    assert_eq!(input.script, OutputScript::Simplified);
}

#[test]
fn submission_readiness_requires_matching_queued_nonce_and_command() {
    let now = Instant::now();
    let (mut state, old_id, _) =
        state_with_queued_operation(Command::SelectedCodesToText, now + Duration::from_secs(10));
    state.cancel();
    let ticket = state.gate.begin(43, now + Duration::from_secs(10)).unwrap();
    let new_id = ticket.id();
    state.pending = Some(PendingOperation {
        ticket,
        command: Command::SelectedTextToCodes,
        target: test_target(),
        dictionary: dictionary(),
        script: OutputScript::Simplified,
        mouse: None,
        receiver: None,
    });

    assert_eq!(
        state.submission_readiness(old_id, Command::SelectedCodesToText),
        SubmissionReadiness::Stale
    );
    assert!(matches!(
        state.submit(old_id, Command::SelectedCodesToText),
        SubmissionResult::Stale
    ));
    assert_eq!(
        state.submission_readiness(new_id, Command::SelectedCodesToText),
        SubmissionReadiness::Stale
    );
    assert!(matches!(
        state.submit(new_id, Command::SelectedCodesToText),
        SubmissionResult::Stale
    ));
    assert_eq!(state.gate.active_id(), Some(new_id));
    assert_eq!(
        state
            .pending
            .as_ref()
            .map(|pending| (pending.ticket.id(), pending.command)),
        Some((new_id, Command::SelectedTextToCodes))
    );
    assert_eq!(
        state.submission_readiness(new_id, Command::SelectedTextToCodes),
        SubmissionReadiness::Ready
    );
}

#[test]
fn submission_readiness_rejects_started_cancelled_and_expired_operations() {
    let now = Instant::now();
    let (mut started, started_id) = state_with_running_operation(Command::SelectedCodesToText);
    assert_eq!(
        started.submission_readiness(started_id, Command::SelectedCodesToText),
        SubmissionReadiness::AlreadyStarted
    );
    assert!(matches!(
        started.submit(started_id, Command::SelectedCodesToText),
        SubmissionResult::AlreadyStarted
    ));
    started
        .pending
        .as_ref()
        .unwrap()
        .ticket
        .cancelled()
        .store(true, Ordering::Release);
    assert_eq!(
        started.submission_readiness(started_id, Command::SelectedCodesToText),
        SubmissionReadiness::AlreadyStarted
    );
    assert!(matches!(
        started.submit(started_id, Command::SelectedCodesToText),
        SubmissionResult::AlreadyStarted
    ));
    assert_eq!(started.gate.active_id(), Some(started_id));

    let (mut cancelled, cancelled_id, cancellation) =
        state_with_queued_operation(Command::SelectedCodesToText, now + Duration::from_secs(10));
    cancellation.store(true, Ordering::Release);
    assert_eq!(
        cancelled.submission_readiness(cancelled_id, Command::SelectedCodesToText),
        SubmissionReadiness::Stale
    );
    assert!(matches!(
        cancelled.submit(cancelled_id, Command::SelectedCodesToText),
        SubmissionResult::Expired
    ));
    assert_eq!(cancelled.gate.active_id(), None);
    assert!(cancelled.pending.is_none());

    let (mut expired, expired_id, _) =
        state_with_queued_operation(Command::SelectedCodesToText, now - Duration::from_secs(1));
    assert_eq!(
        expired.submission_readiness(expired_id, Command::SelectedCodesToText),
        SubmissionReadiness::Expired
    );
    assert!(matches!(
        expired.submit(expired_id, Command::SelectedCodesToText),
        SubmissionResult::Expired
    ));
    assert_eq!(expired.gate.active_id(), None);
    assert!(expired.pending.is_none());
}

#[test]
fn first_submit_starts_one_worker_and_returns_one_cancellation_completion() {
    let command = Command::SelectedCodesToText;
    let (mut state, id, _) =
        state_with_queued_operation(command, Instant::now() + Duration::from_secs(10));
    state.pending.as_mut().unwrap().mouse = Some(MouseStamp::inactive_for_test());
    assert!(
        state.start_worker().is_ok(),
        "selection worker should start"
    );

    assert!(matches!(
        state.submit(id, command),
        SubmissionResult::Started
    ));
    assert!(matches!(
        state.submit(id, command),
        SubmissionResult::AlreadyStarted
    ));
    assert_eq!(state.gate.active_id(), Some(id));

    let receiver = state
        .pending
        .as_mut()
        .unwrap()
        .receiver
        .take()
        .expect("the first submit should install the worker reply receiver");
    let completion = receiver
        .recv_timeout(Duration::from_secs(2))
        .expect("the worker should report the inactive mouse stamp");
    assert_eq!(completion.id, id);
    assert!(matches!(completion.result, Err(JobError::Cancelled)));
    assert!(matches!(
        state.handle_completion(completion, true),
        CompletionAction::Finished(CompletionStatus::Cancelled)
    ));
    assert_eq!(state.gate.active_id(), None);
    assert!(state.pending.is_none());
}

#[test]
fn matching_empty_and_cancelled_error_completions_keep_their_specific_outcome() {
    let (mut empty_state, empty_id) = state_with_running_operation(Command::SelectedCodesToText);
    empty_state
        .pending
        .as_ref()
        .unwrap()
        .ticket
        .cancelled()
        .store(true, Ordering::Release);
    assert!(matches!(
        empty_state.handle_completion(
            Completion {
                id: empty_id,
                result: Ok(None),
            },
            true,
        ),
        CompletionAction::Finished(CompletionStatus::NoResult)
    ));
    assert_eq!(empty_state.gate.active_id(), None);
    assert!(empty_state.pending.is_none());

    let (mut error_state, error_id) = state_with_running_operation(Command::SelectedCodesToText);
    error_state
        .pending
        .as_ref()
        .unwrap()
        .ticket
        .cancelled()
        .store(true, Ordering::Release);
    assert!(matches!(
        error_state.handle_completion(
            Completion {
                id: error_id,
                result: Err(JobError::NoSelection),
            },
            true,
        ),
        CompletionAction::Finished(CompletionStatus::NoSelection)
    ));
    assert_eq!(error_state.gate.active_id(), None);
    assert!(error_state.pending.is_none());
}

#[test]
fn stale_completion_and_finish_cannot_consume_a_newer_operation() {
    let (mut state, old_id) = state_with_running_operation(Command::SelectedCodesToText);
    state.cancel();
    let ticket = state
        .gate
        .begin(43, Instant::now() + Duration::from_secs(10))
        .unwrap();
    let new_id = ticket.id();
    assert!(state.gate.mark_running(new_id));
    state.pending = Some(PendingOperation {
        ticket,
        command: Command::SelectedTextToCodes,
        target: test_target(),
        dictionary: dictionary(),
        script: OutputScript::Traditional,
        mouse: None,
        receiver: None,
    });

    assert!(matches!(
        state.handle_completion(
            Completion {
                id: old_id,
                result: Ok(Some(prepared("old result"))),
            },
            true,
        ),
        CompletionAction::Ignored
    ));
    assert!(!state.finish_matching(old_id));
    assert_eq!(state.gate.active_id(), Some(new_id));
    assert_eq!(
        state.pending.as_ref().map(|pending| pending.ticket.id()),
        Some(new_id)
    );

    assert!(matches!(
        state.handle_completion(
            Completion {
                id: new_id,
                result: Ok(Some(prepared("new result"))),
            },
            true,
        ),
        CompletionAction::Commit(_)
    ));
    assert!(state.gate_is_committing(new_id, true));
    assert!(matches!(
        state.submit(new_id, Command::SelectedTextToCodes),
        SubmissionResult::AlreadyStarted
    ));

    assert!(matches!(
        state.handle_completion(
            Completion {
                id: old_id,
                result: Ok(Some(prepared("duplicate old result"))),
            },
            true,
        ),
        CompletionAction::Ignored
    ));
    assert!(matches!(
        state.handle_completion(
            Completion {
                id: new_id,
                result: Ok(Some(prepared("duplicate new result"))),
            },
            true,
        ),
        CompletionAction::Ignored
    ));
    assert!(!state.finish_matching(old_id));
    assert_eq!(state.gate.active_id(), Some(new_id));
    assert!(state.gate_is_committing(new_id, true));
    assert!(state.finish_matching(new_id));
    assert_eq!(state.gate.active_id(), None);
    assert!(state.pending.is_none());
}

#[test]
fn matching_completion_claims_one_commit_and_matching_finish_is_scoped() {
    let (mut state, id) = state_with_running_operation(Command::SelectedCodesToText);
    let action = state.handle_completion(
        Completion {
            id,
            result: Ok(Some(prepared("converted"))),
        },
        true,
    );
    assert!(matches!(action, CompletionAction::Commit(_)));
    assert!(!state.gate.claim_commit(id, true));

    assert!(state.finish_matching(id));
    assert_eq!(state.gate.active_id(), None);
    assert!(state.pending.is_none());

    let (mut state, old_id) = state_with_running_operation(Command::SelectedCodesToText);
    assert!(state.finish_matching(old_id));
    let ticket = state
        .gate
        .begin(44, Instant::now() + Duration::from_secs(10))
        .unwrap();
    let new_id = ticket.id();
    state.pending = Some(PendingOperation {
        ticket,
        command: Command::SelectedTextToCodes,
        target: test_target(),
        dictionary: dictionary(),
        script: OutputScript::Traditional,
        mouse: None,
        receiver: None,
    });
    assert!(!state.finish_matching(old_id));
    assert_eq!(state.gate.active_id(), Some(new_id));
}

#[test]
fn final_send_guard_allows_one_send_and_never_retries_partial_input() {
    let task = CommitTask {
        id: 7,
        target: test_target(),
        prepared: prepared("converted"),
        mouse: None,
    };
    let rules = ExclusionRules::new(&[], &[]);
    let mut send_calls = 0;
    let mut injections = 0;
    let result = send_commit_with(
        &task,
        &rules,
        |id, activity| id == task.id && activity,
        || true,
        |_target, _prepared, _rules, still_current| {
            send_calls += 1;
            if !still_current() {
                return Err(SendError::Cancelled);
            }
            injections += 1;
            Err(SendError::Partial(1, 4))
        },
    );
    assert!(matches!(result, Err(SendError::Partial(1, 4))));
    assert_eq!(send_calls, 1);
    assert_eq!(injections, 1);
}

#[test]
fn final_send_guard_rejects_a_cancelled_operation_before_injection() {
    let task = CommitTask {
        id: 8,
        target: test_target(),
        prepared: prepared("converted"),
        mouse: None,
    };
    let rules = ExclusionRules::new(&[], &[]);
    let mut send_calls = 0;
    let mut injections = 0;
    let result = send_commit_with(
        &task,
        &rules,
        |_id, _activity| false,
        || true,
        |_target, _prepared, _rules, still_current| {
            send_calls += 1;
            if !still_current() {
                return Err(SendError::Cancelled);
            }
            injections += 1;
            Ok(())
        },
    );
    assert!(matches!(result, Err(SendError::Cancelled)));
    assert_eq!(send_calls, 1);
    assert_eq!(injections, 0);
}

#[test]
fn state_cancellation_after_commit_claim_stops_before_injection() {
    let (mut state, id) = state_with_running_operation(Command::SelectedCodesToText);
    let task = match state.handle_completion(
        Completion {
            id,
            result: Ok(Some(prepared("converted"))),
        },
        true,
    ) {
        CompletionAction::Commit(task) => task,
        _ => panic!("matching completion should claim the commit"),
    };
    assert!(state.gate_is_committing(id, true));

    let state = RefCell::new(state);
    let rules = ExclusionRules::new(&[], &[]);
    let mut send_calls = 0;
    let mut injections = 0;
    let result = send_commit_with(
        &task,
        &rules,
        |operation_id, activity| state.borrow().gate_is_committing(operation_id, activity),
        || true,
        |_target, _prepared, _rules, still_current| {
            send_calls += 1;
            state.borrow_mut().cancel();
            if !still_current() {
                return Err(SendError::Cancelled);
            }
            injections += 1;
            Ok(())
        },
    );

    assert!(matches!(result, Err(SendError::Cancelled)));
    assert_eq!(send_calls, 1);
    assert_eq!(injections, 0);
    assert_eq!(state.borrow().gate.active_id(), None);
}
