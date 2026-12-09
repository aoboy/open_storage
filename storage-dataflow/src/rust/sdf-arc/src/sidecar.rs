//! ARC sidecar state machine (W6.18 slice).
//!
//! Mirrors `arc_sidecar_main.c` without touching pacer internals: the sidecar
//! owns its pacer, an SPSC-shaped ingress ring (single-threaded here; the FFI
//! adapter supplies the atomics), the pending-slot retention rule, the
//! one-pump mode flip, and the W6.10 shadow epoch/records/statistics.
//!
//! Modes: shadow applies every accepted entry immediately and records the QG
//! schedule without applying it again; live applies on schedule; killed is the
//! IMMEDIATE oracle and drains the accepted backlog on the flip pump.
//!
//! Remaining W6.18 work: the Prometheus renderer, the POSIX endpoint, the
//! thread-safe singleton, and the FFI exports. The Rust sidecar is not called
//! by the C build yet; C remains the default and production implementation.

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use crate::heap::Release;
use crate::pacer::Pacer;
use crate::percentile;
use crate::scheduler::SchedulerStats;
use crate::{ArcMode, ArcParams, Schedule};

/// Entry bytes per ingress slot (the C sidecar's `SIDECAR_SLOT_BYTES`).
const SLOT_BYTES: usize = 248;
/// Shadow schedule records retained (the public `ARC_SHADOW_RECORD_CAP`).
const SHADOW_RECORD_CAP: usize = 256;
const SHADOW_RES: usize = 256;
const HISTOGRAM_BUCKETS: usize = 32;

/// Mirrors the C `sdf_histogram_t` bucket rule: le=1, le=2^(i+1)-1, +Inf.
#[derive(Clone, Copy, Debug, Default)]
pub struct Histogram {
    count: u64,
    sum: u64,
    buckets: [u64; HISTOGRAM_BUCKETS],
}

impl Histogram {
    pub fn observe(&mut self, value: u64) {
        self.count += 1;
        self.sum += value;
        self.buckets[bucket_index(value)] += 1;
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn count(&self) -> u64 {
        self.count
    }

    pub fn sum(&self) -> u64 {
        self.sum
    }

    pub fn bucket(&self, index: usize) -> u64 {
        self.buckets.get(index).copied().unwrap_or(0)
    }

    pub fn bucket_bound(index: usize) -> u64 {
        if index == 0 {
            1
        } else if index >= HISTOGRAM_BUCKETS - 1 {
            u64::MAX
        } else {
            (1u64 << (index + 1)) - 1
        }
    }
}

fn bucket_index(value: u64) -> usize {
    if value <= 1 {
        0
    } else {
        (63 - value.leading_zeros() as usize).min(HISTOGRAM_BUCKETS - 1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidecarMode {
    Shadow,
    Live,
    Killed,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SidecarConfig {
    pub capacity: usize,
    pub entry_max: usize,
    pub batch_max: usize,
    pub budget_ns: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    pub accepted: u64,
    pub caller_refused: u64,
    pub invalid: u64,
    pub engine: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShadowRecord {
    pub block_n: u64,
    pub seq: u64,
    pub s_n: u64,
    pub a_n: u64,
    pub t_n: u64,
    pub release_ns: u64,
    pub len: u32,
    pub released: u32,
    pub immediate_applied: u32,
    pub reserved: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShadowStats {
    pub epoch: u64,
    pub schedule_releases: u64,
    pub immediate_applies: u64,
    pub schedule_samples: u64,
    pub budget_alerts: u64,
    pub last_schedule_release_ns: u64,
    pub last_immediate_apply_ns: u64,
    pub scheduled_backlog: u64,
    pub record_total: u64,
    pub record_dropped: u64,
    pub added_p50_ns: f64,
    pub added_p95_ns: f64,
    pub added_p99_ns: f64,
    pub record_count: u32,
    pub active: u32,
    pub schedule_mode: u32,
    pub reserved: u32,
}

#[derive(Clone, Copy)]
struct Slot {
    producer_ts: u64,
    len: usize,
    bytes: [u8; SLOT_BYTES],
}

impl Default for Slot {
    fn default() -> Self {
        Self {
            producer_ts: 0,
            len: 0,
            bytes: [0; SLOT_BYTES],
        }
    }
}

/// Lock-free SPSC ingress: one producer pushes without blocking, the pump
/// pops. A producer mutex keeps the SPSC contract safe if callers race; the
/// pump never takes it, so submission does not wait for apply work.
pub struct Ingress {
    slots: Box<[UnsafeCell<Slot>]>,
    mask: usize,
    entry_max: usize,
    head: AtomicUsize,
    tail: AtomicUsize,
    producer: Mutex<()>,
    accepted: AtomicU64,
    caller_refused: AtomicU64,
    invalid: AtomicU64,
    engine: AtomicU64,
}

// SAFETY: the ring is SPSC — one producer (serialised by `producer`) writes
// `slots[tail & mask]` before publishing `tail`, and the single pump reads
// `slots[head & mask]` before publishing `head`. No two threads touch the
// same slot concurrently.
unsafe impl Sync for Ingress {}

impl Ingress {
    pub fn new(capacity: usize, entry_max: usize) -> Self {
        Self {
            slots: (0..capacity)
                .map(|_| UnsafeCell::new(Slot::default()))
                .collect(),
            mask: capacity - 1,
            entry_max,
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            producer: Mutex::new(()),
            accepted: AtomicU64::new(0),
            caller_refused: AtomicU64::new(0),
            invalid: AtomicU64::new(0),
            engine: AtomicU64::new(0),
        }
    }

    /// Queue one entry. `Full` is caller backpressure (the entry is not
    /// retained); `Invalid` is a rejected length.
    pub fn submit(&self, entry: &[u8], producer_ts: u64) -> Result<(), SubmitError> {
        let _producer = self.producer.lock().unwrap_or_else(|p| p.into_inner());
        if entry.len() > self.entry_max || entry.len() > SLOT_BYTES {
            self.invalid.fetch_add(1, Ordering::Relaxed);
            return Err(SubmitError::Invalid);
        }
        let tail = self.tail.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Acquire);
        if tail.wrapping_sub(head) >= self.slots.len() {
            self.caller_refused.fetch_add(1, Ordering::Relaxed);
            return Err(SubmitError::Full);
        }
        let mut slot = Slot {
            producer_ts,
            len: entry.len(),
            ..Slot::default()
        };
        slot.bytes[..entry.len()].copy_from_slice(entry);
        // SAFETY: the producer owns this index until `tail` is published.
        unsafe {
            *self.slots[tail & self.mask].get() = slot;
        }
        self.tail.store(tail.wrapping_add(1), Ordering::Release);
        self.accepted.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn pop(&self) -> Option<Slot> {
        let head = self.head.load(Ordering::Relaxed);
        let tail = self.tail.load(Ordering::Acquire);
        if head == tail {
            return None;
        }
        // SAFETY: the consumer owns this index until `head` is published.
        let slot = unsafe { *self.slots[head & self.mask].get() };
        self.head.store(head.wrapping_add(1), Ordering::Release);
        Some(slot)
    }

    fn is_empty(&self) -> bool {
        self.head.load(Ordering::Acquire) == self.tail.load(Ordering::Acquire)
    }

    fn note_engine_drop(&self) {
        self.engine.fetch_add(1, Ordering::Relaxed);
    }

    pub fn counters(&self) -> Counters {
        Counters {
            accepted: self.accepted.load(Ordering::Relaxed),
            caller_refused: self.caller_refused.load(Ordering::Relaxed),
            invalid: self.invalid.load(Ordering::Relaxed),
            engine: self.engine.load(Ordering::Relaxed),
        }
    }
}

/// W6.10 shadow evidence: one epoch of QG schedule releases and the accepted
/// entries' immediate applies, plus the retained record window.
struct ShadowEvidence {
    stats: ShadowStats,
    records: [ShadowRecord; SHADOW_RECORD_CAP],
    start: usize,
    count: usize,
    added: [u64; SHADOW_RES],
    added_pos: usize,
    added_n: usize,
    budget_ns: u64,
}

impl ShadowEvidence {
    fn new(budget_ns: u64) -> Self {
        Self {
            stats: ShadowStats::default(),
            records: [ShadowRecord::default(); SHADOW_RECORD_CAP],
            start: 0,
            count: 0,
            added: [0; SHADOW_RES],
            added_pos: 0,
            added_n: 0,
            budget_ns,
        }
    }

    fn enter_epoch(&mut self) {
        let epoch = self.stats.epoch + 1;
        let budget_ns = self.budget_ns;
        *self = Self::new(budget_ns);
        self.stats.epoch = epoch;
        self.stats.active = 1;
        self.stats.schedule_mode = ArcMode::QG as u32;
    }

    fn mark_inactive(&mut self) {
        self.stats.active = 0;
        self.stats.scheduled_backlog = 0;
    }

    fn note_immediate(&mut self, schedule: &Schedule, now_ns: u64) {
        self.stats.immediate_applies += 1;
        self.stats.last_immediate_apply_ns = now_ns;
        self.stats.scheduled_backlog += 1;

        let index = if self.count < SHADOW_RECORD_CAP {
            let index = (self.start + self.count) % SHADOW_RECORD_CAP;
            self.count += 1;
            index
        } else {
            let index = self.start;
            self.start = (self.start + 1) % SHADOW_RECORD_CAP;
            self.stats.record_dropped += 1;
            index
        };
        self.records[index] = ShadowRecord {
            block_n: schedule.block_n,
            seq: schedule.seq,
            s_n: schedule.s_n,
            a_n: schedule.a_n,
            t_n: schedule.t_n,
            len: schedule.len,
            immediate_applied: 1,
            ..ShadowRecord::default()
        };
        self.stats.record_total += 1;
        self.stats.record_count = self.count as u32;
    }

    fn note_release(&mut self, release: &Release, now_ns: u64) {
        self.stats.schedule_releases += 1;
        self.stats.schedule_samples += 1;
        self.stats.last_schedule_release_ns = now_ns;
        self.stats.scheduled_backlog = self.stats.scheduled_backlog.saturating_sub(1);

        let added = now_ns.saturating_sub(release.a_n);
        if self.added_n < SHADOW_RES {
            self.added[self.added_n] = added;
            self.added_n += 1;
        } else {
            self.added[self.added_pos] = added;
            self.added_pos = (self.added_pos + 1) % SHADOW_RES;
        }

        for offset in 0..self.count {
            let index = (self.start + offset) % SHADOW_RECORD_CAP;
            if self.records[index].block_n == release.block_n {
                self.records[index].release_ns = now_ns;
                self.records[index].released = 1;
                break;
            }
        }

        if self.budget_ns > 0 {
            let p99 = percentile(&self.added, self.added_n, 0.99);
            if p99 > self.budget_ns as f64 {
                self.stats.budget_alerts += 1;
            }
        }
    }

    fn snapshot(&self, active: bool) -> ShadowStats {
        let mut stats = self.stats;
        stats.active = u32::from(active);
        stats.record_count = self.count as u32;
        stats.added_p50_ns = percentile(&self.added, self.added_n, 0.50);
        stats.added_p95_ns = percentile(&self.added, self.added_n, 0.95);
        stats.added_p99_ns = percentile(&self.added, self.added_n, 0.99);
        stats
    }

    /// Copy the newest `out.len()` records, oldest first (C copy rule).
    fn copy_records(&self, out: &mut [ShadowRecord]) -> usize {
        let count = self.count.min(out.len());
        let skip = self.count - count;
        for (offset, record) in out.iter_mut().take(count).enumerate() {
            *record = self.records[(self.start + skip + offset) % SHADOW_RECORD_CAP];
        }
        count
    }
}

pub struct Sidecar {
    pacer: Pacer,
    requested_mode: SidecarMode,
    applied_mode: SidecarMode,
    applied: u64,
    pending: Option<Slot>,
    ingress: Arc<Ingress>,
    shadow: ShadowEvidence,
    release_batch: Histogram,
    live_added: Histogram,
    shadow_added: Histogram,
}

impl Sidecar {
    pub fn start(
        params: ArcParams,
        config: SidecarConfig,
        mode: SidecarMode,
    ) -> Result<Self, &'static str> {
        // The C ABI rejects a zero entry_max and a non-power-of-two
        // capacity; the sidecar clamps oversized entries to its slot.
        if config.entry_max == 0 {
            return Err("entry_max must be positive");
        }
        let entry_max = config.entry_max.min(SLOT_BYTES);
        let capacity = config.capacity;
        let pacer = Pacer::with_batch(params, capacity, entry_max, config.batch_max)?;
        let mut sidecar = Self {
            pacer,
            requested_mode: mode,
            applied_mode: mode,
            applied: 0,
            pending: None,
            ingress: Arc::new(Ingress::new(capacity, entry_max)),
            shadow: ShadowEvidence::new(config.budget_ns),
            release_batch: Histogram::default(),
            live_added: Histogram::default(),
            shadow_added: Histogram::default(),
        };
        sidecar.pacer.set_mode(pacer_mode(mode));
        if mode == SidecarMode::Shadow {
            sidecar.shadow.enter_epoch();
        }
        Ok(sidecar)
    }

    /// Desired mode; a flip lands on the next `pump_once` (C parity).
    pub fn mode(&self) -> SidecarMode {
        self.requested_mode
    }

    pub fn applied_mode(&self) -> SidecarMode {
        self.applied_mode
    }

    pub fn set_mode(&mut self, mode: SidecarMode) {
        self.requested_mode = mode;
    }

    /// Queue one entry. `Full` is caller backpressure (the entry is not
    /// retained); `Invalid` is a rejected length. The pump applies it.
    pub fn submit(&mut self, entry: &[u8], producer_ts: u64) -> Result<(), SubmitError> {
        self.ingress.submit(entry, producer_ts)
    }

    /// Shared ingress for the FFI producer; the pump keeps the sidecar lock.
    pub fn ingress(&self) -> Arc<Ingress> {
        Arc::clone(&self.ingress)
    }

    /// One poll iteration: apply a requested flip, drain the ring into the
    /// pacer (retaining a refused entry), then drain due releases to apply.
    /// Returns the number of entries accepted plus releases applied.
    pub fn pump_once(
        &mut self,
        now_ns: u64,
        apply: &mut impl FnMut(&[u8], u64),
    ) -> Result<usize, &'static str> {
        self.apply_transition(now_ns, apply)?;
        let submitted = self.ingest(now_ns, apply)?;
        let mut total = submitted + self.release_due(now_ns, apply)?;
        if self.applied_mode == SidecarMode::Killed {
            loop {
                let released = self.release_due(now_ns, apply)?;
                if released == 0 {
                    break;
                }
                total += released;
            }
        }
        Ok(total)
    }

    pub fn stats(&self) -> SchedulerStats {
        self.pacer.stats()
    }

    pub fn d(&self) -> f64 {
        self.pacer.d()
    }

    pub fn e(&self) -> f64 {
        self.pacer.e()
    }

    pub fn release_batch_histogram(&self) -> &Histogram {
        &self.release_batch
    }

    pub fn live_added_histogram(&self) -> &Histogram {
        &self.live_added
    }

    pub fn shadow_added_histogram(&self) -> &Histogram {
        &self.shadow_added
    }

    pub fn applied(&self) -> u64 {
        self.applied
    }

    pub fn counters(&self) -> Counters {
        self.ingress.counters()
    }

    pub fn shadow_stats(&self) -> ShadowStats {
        self.shadow
            .snapshot(self.applied_mode == SidecarMode::Shadow)
    }

    pub fn shadow_records(&self, out: &mut [ShadowRecord]) -> usize {
        self.shadow.copy_records(out)
    }

    /// Deliver every accepted entry before the sidecar stops (C parity).
    pub fn shutdown(
        &mut self,
        now_ns: u64,
        apply: &mut impl FnMut(&[u8], u64),
    ) -> Result<(), &'static str> {
        for _ in 0..1_000_000 {
            self.ingest(now_ns, apply)?;
            if self.applied_mode == SidecarMode::Shadow {
                self.pacer.discard_all();
                self.shadow.stats.scheduled_backlog = 0;
            } else {
                self.drain_all(now_ns, apply)?;
            }
            if self.pending.is_none() && self.ingress.is_empty() && self.pacer.in_flight() == 0 {
                break;
            }
        }
        self.shadow.mark_inactive();
        Ok(())
    }

    fn apply_transition(
        &mut self,
        now_ns: u64,
        apply: &mut impl FnMut(&[u8], u64),
    ) -> Result<(), &'static str> {
        let want = self.requested_mode;
        if want == self.applied_mode {
            return Ok(());
        }
        match (self.applied_mode, want) {
            // Leaving shadow: every queued entry was applied immediately, so
            // the schedule is evidence only; drop it without applying.
            (SidecarMode::Shadow, _) => {
                self.pacer.discard_all();
                self.shadow.mark_inactive();
            }
            // The kill path re-keys first so it preserves submit order.
            (SidecarMode::Live, SidecarMode::Killed) => self.pacer.flush_ready(now_ns),
            // Leaving live or killed: deliver the accepted backlog first.
            _ => self.drain_all(now_ns, apply)?,
        }
        self.pacer.set_mode(pacer_mode(want));
        if want == SidecarMode::Shadow {
            self.shadow.enter_epoch();
            self.shadow_added.reset();
        }
        self.applied_mode = want;
        Ok(())
    }

    fn ingest(
        &mut self,
        now_ns: u64,
        apply: &mut impl FnMut(&[u8], u64),
    ) -> Result<usize, &'static str> {
        let mut accepted = 0;
        if let Some(slot) = self.pending.take() {
            if !self.ingest_one(&slot, now_ns, apply)? {
                self.pending = Some(slot);
                return Ok(0);
            }
            accepted += 1;
        }
        while let Some(slot) = self.ingress.pop() {
            if !self.ingest_one(&slot, now_ns, apply)? {
                self.pending = Some(slot);
                break;
            }
            accepted += 1;
        }
        Ok(accepted)
    }

    /// Return false when the pacer is full and the entry must be retained.
    fn ingest_one(
        &mut self,
        slot: &Slot,
        now_ns: u64,
        apply: &mut impl FnMut(&[u8], u64),
    ) -> Result<bool, &'static str> {
        if self.pacer.free_slots() == 0 {
            return Ok(false);
        }
        let schedule = match self
            .pacer
            .submit(&slot.bytes[..slot.len], slot.producer_ts, now_ns)
        {
            Ok(schedule) => schedule,
            Err(_) => {
                // The ring already accepted the entry, so this is an engine
                // drop, not caller backpressure.
                self.ingress.note_engine_drop();
                return Ok(true);
            }
        };
        if self.applied_mode == SidecarMode::Shadow {
            self.pacer
                .apply_immediate(schedule.block_n, &mut |bytes| apply(bytes, now_ns))?;
            self.applied += 1;
            self.shadow.note_immediate(&schedule, now_ns);
        }
        Ok(true)
    }

    fn release_due(
        &mut self,
        now_ns: u64,
        apply: &mut impl FnMut(&[u8], u64),
    ) -> Result<usize, &'static str> {
        let mode = self.applied_mode;
        let Self {
            pacer,
            applied,
            shadow,
            release_batch,
            live_added,
            shadow_added,
            ..
        } = self;
        let released = pacer.apply_due(now_ns, &mut |bytes, release, release_ts| {
            let added = release_ts.saturating_sub(release.a_n);
            if mode == SidecarMode::Shadow {
                shadow.note_release(release, release_ts);
                shadow_added.observe(added);
            } else {
                if mode == SidecarMode::Live {
                    live_added.observe(added);
                }
                apply(bytes, release_ts);
                *applied += 1;
            }
        })?;
        if released > 0 {
            release_batch.observe(released as u64);
        }
        Ok(released)
    }

    /// Deliver every accepted entry before a semantics change: live/killed
    /// releases flush first, then drain in batches until empty.
    fn drain_all(
        &mut self,
        now_ns: u64,
        apply: &mut impl FnMut(&[u8], u64),
    ) -> Result<(), &'static str> {
        self.pacer.flush_ready(now_ns);
        loop {
            let released = self.release_due(now_ns, apply)?;
            if released == 0 {
                break;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmitError {
    Full,
    Invalid,
}

fn pacer_mode(mode: SidecarMode) -> ArcMode {
    match mode {
        SidecarMode::Killed => ArcMode::Immediate,
        SidecarMode::Shadow | SidecarMode::Live => ArcMode::QG,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shadow_cap_matches_the_public_abi() {
        assert_eq!(SHADOW_RECORD_CAP as u32, crate::ffi::ARC_SHADOW_RECORD_CAP);
    }

    fn config(capacity: usize, batch_max: usize) -> SidecarConfig {
        SidecarConfig {
            capacity,
            entry_max: 64,
            batch_max,
            budget_ns: 0,
        }
    }

    fn start(mode: SidecarMode, capacity: usize, batch_max: usize) -> Sidecar {
        Sidecar::start(ArcParams::default(), config(capacity, batch_max), mode).unwrap()
    }

    #[test]
    fn killed_applies_at_the_flip_pump() {
        let mut sidecar = start(SidecarMode::Killed, 16, 8);
        for index in 0..10u8 {
            sidecar.submit(&[index; 64], 1_000).unwrap();
        }
        let mut applied = 0;
        assert!(sidecar.pump_once(1_000, &mut |_, _| applied += 1).unwrap() >= 10);
        assert_eq!(applied, 10);
        assert_eq!(sidecar.applied(), 10);
        assert_eq!(sidecar.stats().releases, 10);
        assert_eq!(sidecar.mode(), SidecarMode::Killed);
    }

    #[test]
    fn live_applies_on_schedule() {
        let mut sidecar = start(SidecarMode::Live, 8, 8);
        sidecar.submit(b"a", 0).unwrap();
        let mut applied = 0;
        assert_eq!(
            sidecar
                .pump_once(30_000_000, &mut |_, _| applied += 1)
                .unwrap(),
            1
        );
        assert_eq!(applied, 0);
        assert_eq!(
            sidecar
                .pump_once(40_000_000, &mut |_, _| applied += 1)
                .unwrap(),
            1
        );
        assert_eq!(applied, 1);
        assert_eq!(sidecar.stats().releases, 1);
        assert_eq!(sidecar.stats().added_p99_ns, 10_000_000.0);
    }

    #[test]
    fn shadow_applies_once_immediately_and_records_the_schedule() {
        let mut sidecar = start(SidecarMode::Shadow, 8, 8);
        let stats = sidecar.shadow_stats();
        assert_eq!((stats.epoch, stats.active, stats.schedule_mode), (1, 1, 2));

        sidecar.submit(b"a", 0).unwrap();
        let mut applied = 0;
        sidecar
            .pump_once(1_000_000, &mut |_, _| applied += 1)
            .unwrap();
        assert_eq!(applied, 1);
        let stats = sidecar.shadow_stats();
        assert_eq!(stats.immediate_applies, 1);
        assert_eq!(stats.scheduled_backlog, 1);
        assert_eq!(stats.record_count, 1);
        let mut records = [ShadowRecord::default(); 1];
        assert_eq!(sidecar.shadow_records(&mut records), 1);
        assert_eq!(records[0].block_n, 0);
        assert_eq!(records[0].seq, 0);
        assert_eq!(records[0].released, 0);
        assert_eq!(records[0].immediate_applied, 1);

        sidecar
            .pump_once(10_000_000, &mut |_, _| panic!("shadow poll must not apply"))
            .unwrap();
        let stats = sidecar.shadow_stats();
        assert_eq!(stats.schedule_releases, 1);
        assert_eq!(stats.scheduled_backlog, 0);
        assert_eq!(sidecar.applied(), 1);
        assert_eq!(sidecar.shadow_records(&mut records), 1);
        assert_eq!(records[0].released, 1);
        assert_eq!(records[0].release_ns, 10_000_000);
    }

    #[test]
    fn mode_flip_lands_on_the_next_pump() {
        let mut sidecar = start(SidecarMode::Live, 8, 8);
        sidecar.submit(b"held", 1_000_000_000).unwrap();
        assert_eq!(
            sidecar
                .pump_once(0, &mut |_, _| panic!("held by QG"))
                .unwrap(),
            1
        );
        assert_eq!(sidecar.applied(), 0);
        sidecar.set_mode(SidecarMode::Killed);
        assert_eq!(sidecar.mode(), SidecarMode::Killed);
        let mut applied = 0;
        sidecar.pump_once(0, &mut |_, _| applied += 1).unwrap();
        assert_eq!(applied, 1);
        assert_eq!(sidecar.applied(), 1);

        sidecar.set_mode(SidecarMode::Shadow);
        sidecar.pump_once(0, &mut |_, _| {}).unwrap();
        assert_eq!(sidecar.shadow_stats().epoch, 1);
        sidecar.submit(b"next", 0).unwrap();
        sidecar.pump_once(0, &mut |_, _| applied += 1).unwrap();
        assert_eq!(applied, 2);
        assert_eq!(sidecar.shadow_stats().immediate_applies, 1);
    }

    #[test]
    fn shadow_to_live_discards_the_schedule_without_double_apply() {
        let mut sidecar = start(SidecarMode::Shadow, 8, 8);
        for index in 0..2u64 {
            sidecar.submit(b"x", 1_000_000_000 + index).unwrap();
        }
        let mut applied = 0;
        sidecar.pump_once(0, &mut |_, _| applied += 1).unwrap();
        assert_eq!(applied, 2);
        assert_eq!(sidecar.applied(), 2);
        assert_eq!(sidecar.stats().heap_depth, 2);

        sidecar.set_mode(SidecarMode::Live);
        sidecar
            .pump_once(0, &mut |_, _| panic!("a discarded schedule must not apply"))
            .unwrap();
        assert_eq!(sidecar.applied(), 2);
        assert_eq!(sidecar.stats().heap_depth, 0);
        let stats = sidecar.shadow_stats();
        assert_eq!(stats.active, 0);
        assert_eq!(stats.epoch, 1);
        assert_eq!(stats.scheduled_backlog, 0);
        assert_eq!(stats.record_count, 2);
    }

    #[test]
    fn live_to_shadow_flushes_the_accepted_backlog() {
        let mut sidecar = start(SidecarMode::Live, 8, 8);
        sidecar.submit(b"queued", 1_000_000_000).unwrap();
        sidecar.pump_once(0, &mut |_, _| {}).unwrap();
        assert_eq!(sidecar.stats().heap_depth, 1);

        sidecar.set_mode(SidecarMode::Shadow);
        let mut applied = 0;
        sidecar.pump_once(0, &mut |_, _| applied += 1).unwrap();
        assert_eq!(applied, 1);
        assert_eq!(sidecar.applied(), 1);
        assert_eq!(sidecar.stats().heap_depth, 0);
        let stats = sidecar.shadow_stats();
        assert_eq!((stats.epoch, stats.active), (1, 1));
        assert_eq!(stats.immediate_applies, 0);
        assert_eq!(stats.record_count, 0);
    }

    #[test]
    fn record_ring_retains_the_newest_cap() {
        let mut sidecar = Sidecar::start(
            ArcParams::default(),
            SidecarConfig {
                capacity: 512,
                entry_max: 64,
                batch_max: 128,
                budget_ns: 0,
            },
            SidecarMode::Shadow,
        )
        .unwrap();
        for index in 0..300u64 {
            sidecar.submit(b"x", 1_000_000_000 + index).unwrap();
        }
        sidecar.pump_once(0, &mut |_, _| {}).unwrap();
        let stats = sidecar.shadow_stats();
        assert_eq!(stats.record_total, 300);
        assert_eq!(stats.record_count, SHADOW_RECORD_CAP as u32);
        assert_eq!(stats.record_dropped, 44);

        let mut records = [ShadowRecord::default(); SHADOW_RECORD_CAP];
        assert_eq!(sidecar.shadow_records(&mut records), SHADOW_RECORD_CAP);
        assert_eq!(records[0].block_n, 44);
        assert_eq!(records[SHADOW_RECORD_CAP - 1].block_n, 299);
        for index in 1..SHADOW_RECORD_CAP {
            assert_eq!(records[index].block_n, records[index - 1].block_n + 1);
            assert_eq!(records[index].seq, records[index - 1].seq + 1);
        }
    }

    #[test]
    fn saturation_retains_the_refused_entry() {
        let mut sidecar = start(SidecarMode::Live, 2, 1);
        sidecar.submit(b"a", 1_000_000).unwrap();
        sidecar.submit(b"b", 1_000_000).unwrap();
        assert_eq!(sidecar.submit(b"c", 1_000_000), Err(SubmitError::Full));
        assert_eq!(sidecar.counters().caller_refused, 1);

        sidecar.pump_once(10_000_000, &mut |_, _| {}).unwrap();
        assert_eq!(sidecar.stats().heap_depth, 2);

        sidecar.submit(b"d", 2_000_000).unwrap();
        sidecar.submit(b"e", 2_000_000).unwrap();
        sidecar.pump_once(10_000_000, &mut |_, _| {}).unwrap();
        assert_eq!(sidecar.applied(), 0);
        assert_eq!(sidecar.stats().heap_depth, 2);

        let mut applied = 0;
        for _ in 0..4 {
            sidecar
                .pump_once(100_000_000, &mut |_, _| applied += 1)
                .unwrap();
        }
        assert_eq!(applied, 4);
        assert_eq!(sidecar.applied(), 4);
        assert_eq!(sidecar.stats().heap_depth, 0);
    }

    #[test]
    fn shadow_budget_alerts_on_added_delay() {
        let mut sidecar = Sidecar::start(
            ArcParams::default(),
            SidecarConfig {
                capacity: 8,
                entry_max: 64,
                batch_max: 8,
                budget_ns: 1,
            },
            SidecarMode::Shadow,
        )
        .unwrap();
        sidecar.submit(b"a", 0).unwrap();
        sidecar.pump_once(0, &mut |_, _| {}).unwrap();
        sidecar.pump_once(20_000_000, &mut |_, _| {}).unwrap();
        assert_eq!(sidecar.shadow_stats().budget_alerts, 1);
    }

    #[test]
    fn ingress_is_spsc_safe() {
        let ingress = Arc::new(Ingress::new(8, 64));
        let producer = Arc::clone(&ingress);
        let handle = std::thread::spawn(move || {
            for index in 0..1000u32 {
                let entry = [(index & 0xff) as u8; 64];
                loop {
                    match producer.submit(&entry, index as u64) {
                        Ok(()) => break,
                        Err(SubmitError::Full) => std::thread::yield_now(),
                        Err(SubmitError::Invalid) => panic!("valid entry refused"),
                    }
                }
            }
        });
        let mut seen = 0u32;
        while seen < 1000 {
            if ingress.pop().is_some() {
                seen += 1;
            } else {
                std::thread::yield_now();
            }
        }
        handle.join().unwrap();
        assert!(ingress.is_empty());
        assert_eq!(ingress.counters().accepted, 1000);
    }

    #[test]
    fn invalid_length_is_a_caller_error() {
        let mut sidecar = start(SidecarMode::Live, 8, 8);
        assert_eq!(sidecar.submit(&[0u8; 65], 0), Err(SubmitError::Invalid));
        assert_eq!(sidecar.counters().invalid, 1);
    }
}
