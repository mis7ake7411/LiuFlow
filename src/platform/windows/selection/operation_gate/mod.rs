use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::platform::windows) struct CounterExhausted;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::platform::windows) enum Stage {
    Queued,
    Running,
    Committing,
}

struct ActiveOperation {
    id: usize,
    event_time: u32,
    deadline: Instant,
    cancelled: Arc<AtomicBool>,
    stage: Stage,
}

pub(in crate::platform::windows) struct OperationGate {
    next_id: Option<usize>,
    active: Option<ActiveOperation>,
}

impl Default for OperationGate {
    fn default() -> Self {
        Self {
            next_id: Some(1),
            active: None,
        }
    }
}

impl OperationGate {
    pub(in crate::platform::windows) fn begin(
        &mut self,
        event_time: u32,
        deadline: Instant,
    ) -> Result<Ticket, CounterExhausted> {
        self.cancel();
        let id = self.next_id.ok_or(CounterExhausted)?;
        self.next_id = id.checked_add(1);

        let cancelled = Arc::new(AtomicBool::new(false));
        self.active = Some(ActiveOperation {
            id,
            event_time,
            deadline,
            cancelled: Arc::clone(&cancelled),
            stage: Stage::Queued,
        });
        Ok(Ticket {
            id,
            cancelled,
            deadline,
        })
    }

    pub(in crate::platform::windows) fn mark_running(&mut self, id: usize) -> bool {
        self.mark_running_at(id, Instant::now())
    }

    fn mark_running_at(&mut self, id: usize, now: Instant) -> bool {
        let Some(active) = self.active.as_mut() else {
            return false;
        };
        if active.id != id
            || active.stage != Stage::Queued
            || active.cancelled.load(Ordering::Acquire)
            || now >= active.deadline
        {
            return false;
        }

        active.stage = Stage::Running;
        true
    }

    pub(in crate::platform::windows) fn claim_commit(
        &mut self,
        id: usize,
        activity_current: bool,
    ) -> bool {
        self.claim_commit_at(id, activity_current, Instant::now())
    }

    fn claim_commit_at(&mut self, id: usize, activity_current: bool, now: Instant) -> bool {
        let Some(active) = self.active.as_mut() else {
            return false;
        };
        if active.id != id
            || active.stage != Stage::Running
            || active.cancelled.load(Ordering::Acquire)
            || now >= active.deadline
            || !activity_current
        {
            return false;
        }

        active.stage = Stage::Committing;
        true
    }

    pub(in crate::platform::windows) fn is_committing(
        &self,
        id: usize,
        activity_current: bool,
    ) -> bool {
        self.is_committing_at(id, activity_current, Instant::now())
    }

    fn is_committing_at(&self, id: usize, activity_current: bool, now: Instant) -> bool {
        self.active.as_ref().is_some_and(|active| {
            active.id == id
                && active.stage == Stage::Committing
                && !active.cancelled.load(Ordering::Acquire)
                && now < active.deadline
                && activity_current
        })
    }

    pub(in crate::platform::windows) fn cancel(&mut self) -> bool {
        let Some(active) = self.active.take() else {
            return false;
        };
        active.cancelled.store(true, Ordering::Release);
        true
    }

    pub(in crate::platform::windows) fn cancel_for_focus_event(&mut self, event_time: u32) -> bool {
        let should_cancel = self
            .active
            .as_ref()
            .is_some_and(|active| event_time.wrapping_sub(active.event_time) < (1_u32 << 31));
        should_cancel && self.cancel()
    }

    pub(in crate::platform::windows) fn finish(&mut self, id: usize) -> bool {
        if !self.active.as_ref().is_some_and(|active| active.id == id) {
            return false;
        }
        self.cancel()
    }

    pub(in crate::platform::windows) fn active_id(&self) -> Option<usize> {
        self.active.as_ref().map(|operation| operation.id)
    }

    pub(in crate::platform::windows) fn stage(&self, id: usize) -> Option<Stage> {
        self.active
            .as_ref()
            .filter(|operation| operation.id == id)
            .map(|operation| operation.stage)
    }
}

impl Drop for OperationGate {
    fn drop(&mut self) {
        let _ = self.cancel();
    }
}

#[derive(Clone)]
pub(in crate::platform::windows) struct Ticket {
    id: usize,
    cancelled: Arc<AtomicBool>,
    deadline: Instant,
}

impl Ticket {
    pub(in crate::platform::windows) fn id(&self) -> usize {
        self.id
    }

    pub(in crate::platform::windows) fn cancelled(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancelled)
    }

    pub(in crate::platform::windows) fn deadline(&self) -> Instant {
        self.deadline
    }
}
