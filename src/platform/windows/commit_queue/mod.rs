use std::{collections::VecDeque, time::Instant};

pub(super) const MAX_PENDING_COMMITS: usize = 32;

#[derive(Debug, Eq, PartialEq)]
pub(super) struct PendingCommit<T> {
    pub(super) target: T,
    pub(super) text: String,
}

#[derive(Debug)]
struct QueuedCommit<T> {
    commit: PendingCommit<T>,
    diagnostic_enqueued_at: Option<DiagnosticEnqueueTiming>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct DiagnosticEnqueueTiming {
    pub(super) session_id: u64,
    pub(super) enqueued_at: Instant,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum EnqueueError {
    Full,
    PostFailed(u32),
}

#[derive(Debug)]
pub(super) struct PendingCommitQueue<T> {
    items: VecDeque<QueuedCommit<T>>,
}

impl<T> Default for PendingCommitQueue<T> {
    fn default() -> Self {
        Self {
            items: VecDeque::with_capacity(MAX_PENDING_COMMITS),
        }
    }
}

impl<T> PendingCommitQueue<T> {
    pub(super) fn enqueue_with_diagnostic_timing<F>(
        &mut self,
        commit: PendingCommit<T>,
        diagnostic_session_id: Option<u64>,
        post_wake: F,
    ) -> Result<(), EnqueueError>
    where
        F: FnOnce() -> Result<(), u32>,
    {
        if self.items.len() >= MAX_PENDING_COMMITS {
            return Err(EnqueueError::Full);
        }

        let needs_wake = self.items.is_empty();
        self.items.push_back(QueuedCommit {
            commit,
            diagnostic_enqueued_at: diagnostic_session_id.map(|session_id| {
                DiagnosticEnqueueTiming {
                    session_id,
                    enqueued_at: Instant::now(),
                }
            }),
        });
        if needs_wake {
            if let Err(error) = post_wake() {
                self.items.pop_back();
                return Err(EnqueueError::PostFailed(error));
            }
        }

        Ok(())
    }

    pub(super) fn pop_front_with_diagnostic_timing(
        &mut self,
    ) -> Option<(PendingCommit<T>, Option<DiagnosticEnqueueTiming>)> {
        self.items
            .pop_front()
            .map(|queued| (queued.commit, queued.diagnostic_enqueued_at))
    }

    pub(super) fn clear(&mut self) {
        self.items.clear();
    }

    pub(super) fn retain_targets(&mut self, mut predicate: impl FnMut(&T) -> bool) -> usize {
        let previous_len = self.items.len();
        self.items.retain(|queued| predicate(&queued.commit.target));
        previous_len - self.items.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

#[cfg(test)]
mod tests;
