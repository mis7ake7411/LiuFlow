use std::collections::VecDeque;

pub(super) const MAX_PENDING_COMMITS: usize = 32;

#[derive(Debug, Eq, PartialEq)]
pub(super) struct PendingCommit<T> {
    pub(super) target: T,
    pub(super) text: String,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum EnqueueError {
    Full,
    PostFailed(u32),
}

#[derive(Debug)]
pub(super) struct PendingCommitQueue<T> {
    items: VecDeque<PendingCommit<T>>,
}

impl<T> Default for PendingCommitQueue<T> {
    fn default() -> Self {
        Self {
            items: VecDeque::with_capacity(MAX_PENDING_COMMITS),
        }
    }
}

impl<T> PendingCommitQueue<T> {
    pub(super) fn enqueue<F>(
        &mut self,
        commit: PendingCommit<T>,
        post_wake: F,
    ) -> Result<(), EnqueueError>
    where
        F: FnOnce() -> Result<(), u32>,
    {
        if self.items.len() >= MAX_PENDING_COMMITS {
            return Err(EnqueueError::Full);
        }

        let needs_wake = self.items.is_empty();
        self.items.push_back(commit);
        if needs_wake {
            if let Err(error) = post_wake() {
                self.items.pop_back();
                return Err(EnqueueError::PostFailed(error));
            }
        }

        Ok(())
    }

    pub(super) fn pop_front(&mut self) -> Option<PendingCommit<T>> {
        self.items.pop_front()
    }

    pub(super) fn clear(&mut self) {
        self.items.clear();
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.items.len()
    }
}

#[cfg(test)]
mod tests {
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
}
