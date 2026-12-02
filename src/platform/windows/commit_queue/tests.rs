use std::cell::Cell;

use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct TestFocus {
    foreground: u8,
    focus: u8,
    process_id: u8,
}

fn commit(target: TestFocus, text: &str) -> PendingCommit<TestFocus> {
    PendingCommit {
        target,
        text: text.to_owned(),
    }
}

#[test]
fn commits_keep_their_focus_target_and_fifo_order_with_one_wake() {
    let first_focus = TestFocus {
        foreground: 1,
        focus: 2,
        process_id: 3,
    };
    let second_focus = TestFocus {
        foreground: 4,
        focus: 5,
        process_id: 6,
    };
    let wake_count = Cell::new(0);
    let mut queue = PendingCommitQueue::default();

    assert_eq!(
        queue.enqueue(commit(first_focus, "first"), || {
            wake_count.set(wake_count.get() + 1);
            Ok(())
        }),
        Ok(())
    );
    assert_eq!(
        queue.enqueue(commit(second_focus, "second"), || {
            wake_count.set(wake_count.get() + 1);
            Ok(())
        }),
        Ok(())
    );

    assert_eq!(wake_count.get(), 1);
    assert_eq!(queue.pop_front(), Some(commit(first_focus, "first")));
    assert_eq!(queue.pop_front(), Some(commit(second_focus, "second")));
    assert_eq!(queue.pop_front(), None);
}

#[test]
fn enqueue_timing_is_opt_in_and_tagged_with_its_diagnostic_session() {
    let focus = TestFocus {
        foreground: 1,
        focus: 2,
        process_id: 3,
    };
    let mut queue = PendingCommitQueue::default();

    assert_eq!(
        queue.enqueue_with_diagnostic_timing(commit(focus, "unmeasured"), None, || Ok(())),
        Ok(())
    );
    let (pending, enqueued_at) = queue
        .pop_front_with_diagnostic_timing()
        .expect("queued commit");
    assert_eq!(pending, commit(focus, "unmeasured"));
    assert!(enqueued_at.is_none());

    assert_eq!(
        queue.enqueue_with_diagnostic_timing(commit(focus, "measured"), Some(42), || Ok(())),
        Ok(())
    );
    let (pending, enqueued_at) = queue
        .pop_front_with_diagnostic_timing()
        .expect("queued commit");
    assert_eq!(pending, commit(focus, "measured"));
    let enqueued_at = enqueued_at.expect("diagnostic enqueue timestamp");
    assert_eq!(enqueued_at.session_id, 42);
}

#[test]
fn overflow_keeps_queued_commits_and_drops_only_the_new_item() {
    let wake_count = Cell::new(0);
    let mut queue = PendingCommitQueue::default();

    for index in 0..MAX_PENDING_COMMITS {
        let result = queue.enqueue(
            commit(
                TestFocus {
                    foreground: 1,
                    focus: 2,
                    process_id: 3,
                },
                &index.to_string(),
            ),
            || {
                wake_count.set(wake_count.get() + 1);
                Ok(())
            },
        );
        assert_eq!(result, Ok(()));
    }

    assert_eq!(
        queue.enqueue(
            commit(
                TestFocus {
                    foreground: 7,
                    focus: 8,
                    process_id: 9,
                },
                "overflow",
            ),
            || {
                wake_count.set(wake_count.get() + 1);
                Ok(())
            }
        ),
        Err(EnqueueError::Full)
    );

    assert_eq!(wake_count.get(), 1);
    assert_eq!(queue.len(), MAX_PENDING_COMMITS);
    for index in 0..MAX_PENDING_COMMITS {
        let pending = queue.pop_front().expect("queued commit should remain");
        assert_eq!(pending.text, index.to_string());
    }
    assert_eq!(queue.pop_front(), None);
}

#[test]
fn failed_wake_cancels_only_the_newly_submitted_commit() {
    let mut queue = PendingCommitQueue::default();
    let first_focus = TestFocus {
        foreground: 1,
        focus: 2,
        process_id: 3,
    };
    let next_focus = TestFocus {
        foreground: 4,
        focus: 5,
        process_id: 6,
    };

    assert_eq!(
        queue.enqueue(commit(first_focus, "failed"), || Err(5)),
        Err(EnqueueError::PostFailed(5))
    );
    assert_eq!(queue.pop_front(), None);
    assert_eq!(queue.enqueue(commit(next_focus, "next"), || Ok(())), Ok(()));
    assert_eq!(queue.pop_front(), Some(commit(next_focus, "next")));
}

#[test]
fn clearing_pending_commits_allows_a_new_wake() {
    let focus = TestFocus {
        foreground: 1,
        focus: 2,
        process_id: 3,
    };
    let wake_count = Cell::new(0);
    let mut queue = PendingCommitQueue::default();

    assert_eq!(
        queue.enqueue(commit(focus, "discarded"), || {
            wake_count.set(wake_count.get() + 1);
            Ok(())
        }),
        Ok(())
    );
    queue.clear();
    assert_eq!(queue.pop_front(), None);
    assert_eq!(
        queue.enqueue(commit(focus, "after clear"), || {
            wake_count.set(wake_count.get() + 1);
            Ok(())
        }),
        Ok(())
    );

    assert_eq!(wake_count.get(), 2);
    assert_eq!(queue.pop_front(), Some(commit(focus, "after clear")));
}

#[test]
fn retain_targets_removes_matching_items_and_preserves_remaining_fifo() {
    let old_first = TestFocus {
        foreground: 1,
        focus: 2,
        process_id: 3,
    };
    let current_first = TestFocus {
        foreground: 4,
        focus: 5,
        process_id: 6,
    };
    let old_second = TestFocus {
        foreground: 1,
        focus: 7,
        process_id: 8,
    };
    let current_second = TestFocus {
        foreground: 4,
        focus: 9,
        process_id: 10,
    };
    let wake_count = Cell::new(0);
    let mut queue = PendingCommitQueue::default();

    for pending in [
        commit(old_first, "old first"),
        commit(current_first, "current first"),
        commit(old_second, "old second"),
        commit(current_second, "current second"),
    ] {
        assert_eq!(
            queue.enqueue(pending, || {
                wake_count.set(wake_count.get() + 1);
                Ok(())
            }),
            Ok(())
        );
    }

    assert_eq!(queue.retain_targets(|target| target.foreground == 4), 2);

    assert_eq!(wake_count.get(), 1);
    assert_eq!(
        queue.pop_front(),
        Some(commit(current_first, "current first"))
    );
    assert_eq!(
        queue.pop_front(),
        Some(commit(current_second, "current second"))
    );
    assert_eq!(queue.pop_front(), None);
}

#[test]
fn retain_targets_with_all_items_keeps_queue_and_order_unchanged() {
    let first = TestFocus {
        foreground: 1,
        focus: 2,
        process_id: 3,
    };
    let second = TestFocus {
        foreground: 4,
        focus: 5,
        process_id: 6,
    };
    let wake_count = Cell::new(0);
    let mut queue = PendingCommitQueue::default();

    for pending in [commit(first, "first"), commit(second, "second")] {
        assert_eq!(
            queue.enqueue(pending, || {
                wake_count.set(wake_count.get() + 1);
                Ok(())
            }),
            Ok(())
        );
    }

    assert_eq!(queue.retain_targets(|_| true), 0);

    assert_eq!(wake_count.get(), 1);
    assert_eq!(queue.pop_front(), Some(commit(first, "first")));
    assert_eq!(queue.pop_front(), Some(commit(second, "second")));
    assert_eq!(queue.pop_front(), None);
}

#[test]
fn retain_targets_removing_all_items_allows_a_new_wake() {
    let focus = TestFocus {
        foreground: 1,
        focus: 2,
        process_id: 3,
    };
    let wake_count = Cell::new(0);
    let mut queue = PendingCommitQueue::default();

    for text in ["first", "second"] {
        assert_eq!(
            queue.enqueue(commit(focus, text), || {
                wake_count.set(wake_count.get() + 1);
                Ok(())
            }),
            Ok(())
        );
    }

    assert_eq!(queue.retain_targets(|_| false), 2);
    assert_eq!(queue.pop_front(), None);
    assert_eq!(
        queue.enqueue(commit(focus, "after removal"), || {
            wake_count.set(wake_count.get() + 1);
            Ok(())
        }),
        Ok(())
    );

    assert_eq!(wake_count.get(), 2);
    assert_eq!(queue.pop_front(), Some(commit(focus, "after removal")));
    assert_eq!(queue.pop_front(), None);
}

impl<T> PendingCommitQueue<T> {
    pub(in crate::platform::windows) fn enqueue<F>(
        &mut self,
        commit: PendingCommit<T>,
        post_wake: F,
    ) -> Result<(), EnqueueError>
    where
        F: FnOnce() -> Result<(), u32>,
    {
        self.enqueue_with_diagnostic_timing(commit, None, post_wake)
    }

    pub(in crate::platform::windows) fn pop_front(&mut self) -> Option<PendingCommit<T>> {
        self.pop_front_with_diagnostic_timing()
            .map(|(commit, _)| commit)
    }

    pub(in crate::platform::windows) fn len(&self) -> usize {
        self.items.len()
    }
}
