use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::{CounterExhausted, OperationGate, Stage};

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(30)
}

fn assert_cancelled(ticket: &super::Ticket) {
    assert!(ticket.cancelled().load(Ordering::Acquire));
}

#[test]
fn beginning_a_new_operation_cancels_the_old_ticket_and_rejects_its_nonce() {
    let mut gate = OperationGate::default();
    let old = gate.begin(100, deadline()).expect("first operation starts");
    let current = gate.begin(101, deadline()).expect("next operation starts");

    assert_eq!(old.id(), 1);
    assert_eq!(current.id(), 2);
    assert_cancelled(&old);
    assert!(!gate.mark_running(old.id()));
    assert!(!gate.finish(old.id()));
    assert_eq!(gate.active_id(), Some(current.id()));
    assert!(gate.mark_running(current.id()));
}

#[test]
fn stage_transitions_are_one_way_and_commit_can_be_claimed_only_once() {
    let mut gate = OperationGate::default();
    let ticket = gate.begin(100, deadline()).expect("operation starts");

    assert_eq!(gate.stage(ticket.id()), Some(Stage::Queued));
    assert_eq!(gate.stage(ticket.id() + 1), None);
    assert!(!gate.claim_commit(ticket.id(), true));
    assert!(gate.mark_running(ticket.id()));
    assert_eq!(gate.stage(ticket.id()), Some(Stage::Running));
    assert!(!gate.mark_running(ticket.id()));
    assert!(!gate.claim_commit(ticket.id(), false));
    assert!(!gate.is_committing(ticket.id(), true));
    assert!(gate.claim_commit(ticket.id(), true));
    assert_eq!(gate.stage(ticket.id()), Some(Stage::Committing));
    assert!(!gate.claim_commit(ticket.id(), true));
    assert!(gate.is_committing(ticket.id(), true));
    assert!(!gate.is_committing(ticket.id(), false));

    assert!(gate.finish(ticket.id()));
    assert_eq!(gate.stage(ticket.id()), None);
    assert_cancelled(&ticket);
    assert!(!gate.is_committing(ticket.id(), true));
}

#[test]
fn stale_ids_cannot_consume_or_finish_the_current_operation() {
    let mut gate = OperationGate::default();
    let current = gate.begin(100, deadline()).expect("operation starts");
    let stale_id = current.id() + 1;

    assert!(!gate.mark_running(stale_id));
    assert!(!gate.finish(stale_id));
    assert_eq!(gate.active_id(), Some(current.id()));
    assert!(gate.mark_running(current.id()));
    assert_eq!(gate.active_id(), Some(current.id()));
}

#[test]
fn cancel_and_drop_set_the_ticket_flag_and_clear_the_active_operation() {
    let mut gate = OperationGate::default();
    let ticket = gate.begin(100, deadline()).expect("operation starts");
    let clone = ticket.clone();

    assert!(gate.cancel());
    assert_cancelled(&ticket);
    assert_cancelled(&clone);
    assert_eq!(gate.active_id(), None);
    assert!(!gate.cancel());

    let dropped_ticket = {
        let mut dropping_gate = OperationGate::default();
        let ticket = dropping_gate
            .begin(100, deadline())
            .expect("operation starts");
        drop(dropping_gate);
        ticket
    };
    assert_cancelled(&dropped_ticket);
}

#[test]
fn expired_deadlines_block_running_and_commit_without_waiting() {
    let now = Instant::now();
    let mut gate = OperationGate::default();
    let queued = gate.begin(100, now).expect("ticket is still issued");

    assert!(!gate.mark_running_at(queued.id(), now));
    assert_eq!(gate.active_id(), Some(queued.id()));

    let mut gate = OperationGate::default();
    let running = gate
        .begin(100, now + Duration::from_secs(30))
        .expect("ticket is issued");
    assert!(gate.mark_running_at(running.id(), now));
    assert!(!gate.claim_commit_at(running.id(), true, running.deadline()));
    assert!(!gate.is_committing_at(running.id(), true, running.deadline()));
}

#[test]
fn activity_must_be_current_to_claim_commit() {
    let mut gate = OperationGate::default();
    let ticket = gate.begin(100, deadline()).expect("operation starts");

    assert!(gate.mark_running(ticket.id()));
    assert!(!gate.claim_commit(ticket.id(), false));
    assert!(!gate.is_committing(ticket.id(), true));
    assert!(gate.claim_commit(ticket.id(), true));
    assert!(gate.is_committing(ticket.id(), true));
}

#[test]
fn externally_set_cancellation_flag_blocks_running_claim_and_commit_guard() {
    let mut queued_gate = OperationGate::default();
    let queued = queued_gate
        .begin(100, deadline())
        .expect("operation starts");
    queued.cancelled().store(true, Ordering::Release);
    assert!(!queued_gate.mark_running(queued.id()));

    let mut running_gate = OperationGate::default();
    let running = running_gate
        .begin(100, deadline())
        .expect("operation starts");
    assert!(running_gate.mark_running(running.id()));
    running.cancelled().store(true, Ordering::Release);
    assert!(!running_gate.claim_commit(running.id(), true));

    let mut committing_gate = OperationGate::default();
    let committing = committing_gate
        .begin(100, deadline())
        .expect("operation starts");
    assert!(committing_gate.mark_running(committing.id()));
    assert!(committing_gate.claim_commit(committing.id(), true));
    committing.cancelled().store(true, Ordering::Release);
    assert!(!committing_gate.is_committing(committing.id(), true));
}

#[test]
fn cancelling_after_commit_invalidates_the_commit_and_clears_the_ticket() {
    let mut gate = OperationGate::default();
    let ticket = gate.begin(100, deadline()).expect("operation starts");
    assert!(gate.mark_running(ticket.id()));
    assert!(gate.claim_commit(ticket.id(), true));
    assert!(gate.is_committing(ticket.id(), true));

    assert!(gate.cancel());
    assert_cancelled(&ticket);
    assert_eq!(gate.active_id(), None);
    assert!(!gate.is_committing(ticket.id(), true));
}

#[test]
fn deadline_expiry_invalidates_an_already_claimed_commit_at_the_deadline() {
    let now = Instant::now();
    let mut gate = OperationGate::default();
    let ticket = gate
        .begin(100, now + Duration::from_secs(30))
        .expect("operation starts");

    assert!(gate.mark_running_at(ticket.id(), now));
    assert!(gate.claim_commit_at(ticket.id(), true, now));
    assert!(gate.is_committing_at(ticket.id(), true, now));
    assert!(!gate.is_committing_at(ticket.id(), true, ticket.deadline()));
}

#[test]
fn exhausted_nonce_counter_never_wraps_or_reuses_an_id() {
    let mut gate = OperationGate::default();
    gate.next_id = Some(usize::MAX);
    let last = gate
        .begin(100, deadline())
        .expect("last representable nonce is usable");
    assert_eq!(last.id(), usize::MAX);

    assert!(matches!(gate.begin(101, deadline()), Err(CounterExhausted)));
    assert_cancelled(&last);
    assert_eq!(gate.active_id(), None);
    assert!(matches!(gate.begin(102, deadline()), Err(CounterExhausted)));
}

#[test]
fn focus_event_timestamps_handle_wrap_and_ignore_older_notifications() {
    let mut gate = OperationGate::default();
    let wrapped_start = u32::MAX - 5;
    let after_wrap = gate
        .begin(wrapped_start, deadline())
        .expect("operation starts");

    assert!(gate.cancel_for_focus_event(3));
    assert_cancelled(&after_wrap);
    assert_eq!(gate.active_id(), None);

    let mut gate = OperationGate::default();
    let before_wrap = gate.begin(3, deadline()).expect("operation starts");
    assert!(!gate.cancel_for_focus_event(u32::MAX - 5));
    assert!(!before_wrap.cancelled().load(Ordering::Acquire));
    assert_eq!(gate.active_id(), Some(before_wrap.id()));
    assert!(gate.cancel_for_focus_event(3));
    assert_cancelled(&before_wrap);
}
