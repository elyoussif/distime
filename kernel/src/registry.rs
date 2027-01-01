use std::{
    collections::HashMap,
    sync::{Arc, atomic::AtomicU64},
    time::Duration,
};

use manifest::types::{Asset, Routes};
use serde_json::Value;
use tokio::sync::{
    OwnedRwLockReadGuard, OwnedRwLockWriteGuard, OwnedSemaphorePermit, RwLock, Semaphore, mpsc,
};

pub type SystemsRegistry = Arc<RwLock<HashMap<String, SystemHandle>>>;

/// Scheduling class. Each lane is its own bounded queue + sequential worker:
/// within-lane order survives, cross-lane order was never a promise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    Interaction,
    Autocomplete,
    Event,
    Job,
}

impl Lane {
    pub const ALL: [Lane; 4] = [
        Lane::Interaction,
        Lane::Autocomplete,
        Lane::Event,
        Lane::Job,
    ];

    pub fn idx(self) -> usize {
        match self {
            Lane::Interaction => 0,
            Lane::Autocomplete => 1,
            Lane::Event => 2,
            Lane::Job => 3,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Lane::Interaction => "interaction",
            Lane::Autocomplete => "autocomplete",
            Lane::Event => "event",
            Lane::Job => "job",
        }
    }

    pub fn capacity(self) -> usize {
        match self {
            Lane::Autocomplete => 4,
            Lane::Interaction => 32,
            Lane::Event | Lane::Job => 16,
        }
    }

    /// How many workers drain this lane. Interactions have no cross-user
    /// ordering requirement, so one slow handler must not starve the others;
    /// events keep exactly one worker because audit/event correlation depends
    /// on order. Jobs stay sequential so a job never interleaves with itself.
    pub fn concurrency(self) -> usize {
        match self {
            Lane::Interaction => 4,
            _ => 1,
        }
    }

    /// Outer watchdog for one item on this lane.
    pub fn budget(self) -> Duration {
        match self {
            Lane::Interaction | Lane::Event => Duration::from_secs(15),
            // Autocomplete has no defer callback. Reserve one second of
            // Discord's three-second deadline for sending the choices response.
            Lane::Autocomplete => Duration::from_secs(2),
            Lane::Job => Duration::from_secs(30),
        }
    }
}

#[derive(Clone, Default)]
pub struct SystemState {
    pub routes: Routes,
    pub api_routes: manifest::resolve::RouteTable,
    pub commands: Vec<Value>,
    pub assets: HashMap<String, Asset>,
}

#[derive(Clone)]
pub struct LaneHandle {
    pub tx: mpsc::Sender<Work>,
    pub admission: Arc<Semaphore>,
    pub dropped: Arc<AtomicU64>,
    pub worker_restarts: Arc<AtomicU64>,
}

#[derive(Clone)]
pub struct SystemHandle {
    pub lanes: [LaneHandle; 4],
    pub state: Arc<RwLock<Arc<SystemState>>>,
    /// Shared generation barrier: work holds a read guard from state snapshot
    /// through completion; hot reload holds the write guard while replacing
    /// database definitions and the in-memory route state.
    generation: Arc<RwLock<()>>,
    pub intents: Arc<AtomicU64>,
}

impl SystemHandle {
    pub fn channel(state: Arc<SystemState>) -> (Self, [mpsc::Receiver<Work>; 4]) {
        let mut txs = Vec::with_capacity(4);
        let mut rxs = Vec::with_capacity(4);
        for lane in Lane::ALL {
            let (tx, rx) = mpsc::channel(lane.capacity());
            txs.push(LaneHandle {
                tx,
                admission: Arc::new(Semaphore::new(lane.concurrency())),
                dropped: Arc::new(AtomicU64::new(0)),
                worker_restarts: Arc::new(AtomicU64::new(0)),
            });
            rxs.push(rx);
        }
        let handle = Self {
            lanes: txs
                .try_into()
                .unwrap_or_else(|_| unreachable!("exactly four lane handles were created")),
            state: Arc::new(RwLock::new(state)),
            generation: Arc::new(RwLock::new(())),
            intents: Arc::new(AtomicU64::new(0)),
        };
        (handle, rxs.try_into().expect("four receivers"))
    }

    /// Pin a work item to the currently installed application generation.
    /// Call this before reading state and retain the guard until the item ends.
    pub async fn read_generation(&self) -> OwnedRwLockReadGuard<()> {
        self.generation.clone().read_owned().await
    }

    /// Exclude all application work while installing a new database/runtime
    /// generation. The caller must publish the new state before dropping it.
    pub async fn write_generation(&self) -> OwnedRwLockWriteGuard<()> {
        self.generation.clone().write_owned().await
    }

    /// Reserve an interaction worker slot before placing work on its queue.
    /// This prevents accepted interactions from waiting behind a full set of
    /// long-running handlers until Discord's initial-response deadline passes.
    pub fn try_admit(&self, lane: Lane) -> Option<OwnedSemaphorePermit> {
        self.lanes[lane.idx()]
            .admission
            .clone()
            .try_acquire_owned()
            .ok()
    }
}

pub enum Work {
    Interaction(Value, Option<OwnedSemaphorePermit>),
    Autocomplete(Value, Option<OwnedSemaphorePermit>),
    Event {
        name: String,
        payload: Value,
        delivery_id: Option<String>,
        claim_generation: Option<u64>,
    },
    Job {
        name: String,
        params: Value,
        instance: Option<String>,
    },
}

impl Work {
    pub fn lane(&self) -> Lane {
        match self {
            Work::Interaction(..) => Lane::Interaction,
            Work::Autocomplete(..) => Lane::Autocomplete,
            Work::Event { .. } => Lane::Event,
            Work::Job { .. } => Lane::Job,
        }
    }
}

/// Wait for one bounded lane slot instead of shedding event work.
pub async fn enqueue_wait(system: &str, handle: &SystemHandle, work: Work) -> bool {
    let lane = work.lane();
    let slot = &handle.lanes[lane.idx()];
    if slot.tx.send(work).await.is_ok() {
        return true;
    }
    let dropped = slot
        .dropped
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        + 1;
    if dropped == 1 || dropped.is_multiple_of(100) {
        tracing::warn!(
            system,
            lane = lane.as_str(),
            "lane is closed -- {dropped} item(s) could not be delivered"
        );
    }
    false
}

/// A full lane sheds work (counted) instead of growing without bound.
pub fn enqueue(system: &str, handle: &SystemHandle, work: Work) -> bool {
    let lane = work.lane();
    let slot = &handle.lanes[lane.idx()];
    if slot.tx.try_send(work).is_ok() {
        return true;
    }
    let dropped = slot
        .dropped
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        + 1;
    if dropped == 1 || dropped.is_multiple_of(100) {
        tracing::warn!(
            system,
            lane = lane.as_str(),
            "lane saturated -- {dropped} item(s) dropped so far"
        );
    }
    false
}

#[cfg(test)]
mod generation_barrier_tests {
    use super::{SystemHandle, SystemState};
    use std::sync::Arc;
    use tokio::sync::oneshot;

    #[tokio::test]
    async fn reload_waits_for_active_work_and_blocks_new_work_until_publication() {
        let (handle, _receivers) = SystemHandle::channel(Arc::new(SystemState::default()));
        let active_work = handle.read_generation().await;

        let writer_handle = handle.clone();
        let (writer_entered_tx, writer_entered_rx) = oneshot::channel();
        let (release_writer_tx, release_writer_rx) = oneshot::channel();
        let writer = tokio::spawn(async move {
            let _exclusive = writer_handle.write_generation().await;
            writer_entered_tx
                .send(())
                .expect("test should still await the reload lock");
            release_writer_rx
                .await
                .expect("test should release the reload lock");
        });

        tokio::task::yield_now().await;
        assert!(
            writer_entered_rx
                .try_recv()
                .is_err(),
            "reload must not enter while old-generation work is active"
        );
        drop(active_work);
        writer_entered_rx
            .await
            .expect("reload should enter after old-generation work finishes");

        let reader_handle = handle.clone();
        let (reader_entered_tx, reader_entered_rx) = oneshot::channel();
        let reader = tokio::spawn(async move {
            let _work = reader_handle.read_generation().await;
            reader_entered_tx
                .send(())
                .expect("test should still await the new work");
        });
        tokio::task::yield_now().await;
        assert!(
            reader_entered_rx
                .try_recv()
                .is_err(),
            "new work must wait until the new generation is published"
        );

        release_writer_tx
            .send(())
            .expect("reload task should still be holding the exclusive lock");
        reader_entered_rx
            .await
            .expect("new work should enter after publication lock is released");
        writer.await.expect("reload lock task should complete");
        reader.await.expect("new work lock task should complete");
    }
}

#[cfg(test)]
mod backpressure_tests {
    use super::{Lane, SystemHandle, SystemState, Work, enqueue_wait};
    use std::sync::Arc;

    #[test]
    fn interaction_admission_is_limited_to_worker_concurrency() {
        let state = Arc::new(SystemState::default());
        let (handle, _receivers) = SystemHandle::channel(state);
        let mut permits = Vec::new();

        for _ in 0..Lane::Interaction.concurrency() {
            permits.push(
                handle
                    .try_admit(Lane::Interaction)
                    .expect("each available interaction worker should admit one request"),
            );
        }
        assert!(
            handle.try_admit(Lane::Interaction).is_none(),
            "a fully occupied interaction lane must reject additional work immediately"
        );

        drop(permits);
        assert!(
            handle.try_admit(Lane::Interaction).is_some(),
            "a completed interaction must release its admission slot"
        );
    }

    #[test]
    fn autocomplete_budget_leaves_time_for_its_initial_callback() {
        assert_eq!(
            Lane::Autocomplete.budget(),
            std::time::Duration::from_secs(2)
        );
        assert!(
            Lane::Autocomplete.budget() < std::time::Duration::from_secs(3),
            "autocomplete must finish its query before the callback deadline"
        );
    }

    #[test]
    fn autocomplete_admission_has_its_own_worker_slot() {
        let state = Arc::new(SystemState::default());
        let (handle, _receivers) = SystemHandle::channel(state);

        let _permit = handle
            .try_admit(Lane::Autocomplete)
            .expect("the autocomplete worker should admit one request");
        assert!(
            handle.try_admit(Lane::Autocomplete).is_none(),
            "autocomplete must not queue behind an already-running autocomplete handler"
        );
    }

    #[tokio::test]
    async fn event_delivery_waits_for_bounded_capacity_instead_of_dropping() {
        let state = Arc::new(SystemState::default());
        let (handle, mut receivers) = SystemHandle::channel(state);
        let lane = &handle.lanes[Lane::Event.idx()];
        for index in 0..Lane::Event.capacity() {
            assert!(
                lane.tx
                    .try_send(Work::Event {
                        name: "message_create".into(),
                        payload: serde_json::json!({ "index": index }),
                        delivery_id: None,
                        claim_generation: None,
                    })
                    .is_ok()
            );
        }

        let sending = tokio::spawn({
            let handle = handle.clone();
            async move {
                enqueue_wait(
                    "observer",
                    &handle,
                    Work::Event {
                        name: "message_create".into(),
                        payload: serde_json::json!({ "index": "blocked" }),
                        delivery_id: None,
                        claim_generation: None,
                    },
                )
                .await
            }
        });
        tokio::task::yield_now().await;
        assert!(
            !sending.is_finished(),
            "full event lane should apply backpressure"
        );

        let first = receivers[Lane::Event.idx()].recv().await.unwrap();
        assert!(matches!(first, Work::Event { .. }));
        assert!(
            sending.await.unwrap(),
            "waiting event should enter the freed slot"
        );
        assert_eq!(lane.tx.capacity(), 0);
    }
}
