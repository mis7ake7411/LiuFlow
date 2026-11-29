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

    pub(super) fn retain_targets(&mut self, mut predicate: impl FnMut(&T) -> bool) -> usize {
        let previous_len = self.items.len();
        self.items.retain(|commit| predicate(&commit.target));
        previous_len - self.items.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.items.len()
    }
}

#[cfg(test)]
mod tests;
