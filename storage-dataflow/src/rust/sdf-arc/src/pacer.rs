//! ARC slab and apply boundary (W6.18 slice).
//!
//! Owns caller payload storage and invokes an apply callback exactly once per
//! released entry. Storage is allocated at construction and reused, so the
//! submit/apply path never allocates. The C pacer remains the default; this is
//! the Rust shape the FFI adapter and the Rust sidecar wrap.

use crate::heap::Release;
use crate::scheduler::{Scheduler, SchedulerStats};
use crate::{ArcMode, ArcParams, Schedule};

/// Minimum capacity the C ABI accepts: a power of two >= 2.
fn valid_capacity(capacity: usize) -> bool {
    capacity >= 2 && capacity.is_power_of_two()
}

pub struct Pacer {
    scheduler: Scheduler,
    /// Entry bytes per slot (`entry_max` bytes each), allocated once.
    slots: Vec<Box<[u8]>>,
    lens: Vec<usize>,
    used: Vec<bool>,
    free: Vec<u32>,
    /// Slot for a block, indexed by `block_n % capacity` (at most
    /// `capacity` blocks are in flight, so entries cannot collide).
    block_slots: Vec<u32>,
    entry_max: usize,
    capacity: usize,
    batch_max: usize,
}

impl Pacer {
    pub fn new(params: ArcParams, capacity: usize, entry_max: usize) -> Result<Self, &'static str> {
        Self::with_batch(params, capacity, entry_max, 0)
    }

    pub fn with_batch(
        params: ArcParams,
        capacity: usize,
        entry_max: usize,
        batch_max: usize,
    ) -> Result<Self, &'static str> {
        if !valid_capacity(capacity) {
            return Err("capacity must be a power of two >= 2");
        }
        if entry_max == 0 {
            return Err("entry_max must be positive");
        }
        let mut free = (0..capacity as u32).rev().collect::<Vec<_>>();
        free.shrink_to_fit();
        Ok(Self {
            scheduler: Scheduler::new(params, capacity)?,
            slots: (0..capacity)
                .map(|_| vec![0u8; entry_max].into_boxed_slice())
                .collect(),
            lens: vec![0; capacity],
            used: vec![false; capacity],
            free,
            block_slots: vec![u32::MAX; capacity],
            entry_max,
            capacity,
            batch_max: if batch_max == 0 { 64 } else { batch_max },
        })
    }

    pub fn submit(&mut self, entry: &[u8], s_n: u64, a_n: u64) -> Result<Schedule, &'static str> {
        if entry.len() > self.entry_max {
            return Err("entry too large");
        }
        let slot = self.free.pop().ok_or("slab full")?;
        let index = slot as usize;
        let len = entry.len();
        self.slots[index][..len].copy_from_slice(entry);
        self.lens[index] = len;
        self.used[index] = true;
        match self.scheduler.submit_with_slot(s_n, a_n, len, slot) {
            Ok(schedule) => {
                self.block_slots[schedule.block_n as usize % self.capacity] = slot;
                Ok(schedule)
            }
            Err(error) => {
                self.used[index] = false;
                self.free.push(slot);
                Err(error)
            }
        }
    }

    /// Apply a queued block now without removing it from the schedule (the
    /// shadow path). The slot stays owned until the schedule releases it.
    pub fn apply_immediate(
        &mut self,
        block_n: u64,
        apply: &mut impl FnMut(&[u8]),
    ) -> Result<(), &'static str> {
        let index = block_n as usize % self.capacity;
        let slot = self.block_slots[index];
        if slot == u32::MAX || !self.used[slot as usize] {
            return Err("unknown block");
        }
        let index = slot as usize;
        apply(&self.slots[index][..self.lens[index]]);
        Ok(())
    }

    /// Release due entries through a callback. Mirrors the C `arc_poll`
    /// batch loop: `batch_max` bounds the number of drain passes, and one
    /// pass releases everything due (the C `arc_drain` is unbounded).
    pub fn apply_due(
        &mut self,
        now_ns: u64,
        apply: &mut impl FnMut(&[u8], &Release, u64),
    ) -> Result<usize, &'static str> {
        let Self {
            scheduler,
            slots,
            lens,
            used,
            free,
            batch_max,
            ..
        } = self;
        let mut total = 0usize;
        while total < *batch_max {
            let released = scheduler.drain_with(now_ns, usize::MAX, &mut |release| {
                let slot = release.slot as usize;
                apply(&slots[slot][..lens[slot]], &release, now_ns);
                used[slot] = false;
                free.push(release.slot);
            })?;
            if released == 0 {
                break;
            }
            total += released;
        }
        Ok(total)
    }

    /// Drop the queued schedule without applying it and release the slots.
    pub fn discard_all(&mut self) {
        let Self {
            scheduler,
            used,
            free,
            ..
        } = self;
        scheduler.discard_with(&mut |release| {
            used[release.slot as usize] = false;
            free.push(release.slot);
        });
    }

    /// Re-key the queue for immediate delivery (the kill path).
    pub fn flush_ready(&mut self, now_ns: u64) {
        self.scheduler.flush_ready(now_ns);
    }

    pub fn stats(&self) -> SchedulerStats {
        self.scheduler.stats()
    }

    pub fn d(&self) -> f64 {
        self.scheduler.d()
    }

    pub fn e(&self) -> f64 {
        self.scheduler.e()
    }

    pub fn mode(&self) -> ArcMode {
        self.scheduler.mode()
    }

    pub fn set_mode(&mut self, mode: ArcMode) {
        self.scheduler.set_mode(mode);
    }

    pub fn set_rtt(&mut self, rtt_sm_ns: u64) {
        self.scheduler.set_rtt(rtt_sm_ns);
    }

    /// Test seam (W6.18 differential): current auto parameters.
    pub fn debug_params(&self) -> (u64, u64, u64) {
        self.scheduler.debug_params()
    }

    pub fn free_slots(&self) -> usize {
        self.free.len()
    }

    pub fn in_flight(&self) -> usize {
        self.scheduler.stats().heap_depth as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_once_and_reuse_slot() {
        let mut pacer = Pacer::new(ArcParams::default(), 2, 16).unwrap();
        pacer.submit(b"aaa", 0, 0).unwrap();
        pacer.submit(b"bbb", 0, 1).unwrap();
        assert_eq!(pacer.free_slots(), 0);
        assert_eq!(pacer.submit(b"ccc", 0, 2), Err("slab full"));

        let mut seen = Vec::new();
        let count = pacer
            .apply_due(60_000_000, &mut |bytes, _, _| seen.push(bytes.to_vec()))
            .unwrap();
        assert_eq!(count, 2);
        assert_eq!(seen, vec![b"aaa".to_vec(), b"bbb".to_vec()]);
        assert_eq!(pacer.free_slots(), 2);
        assert_eq!(pacer.stats().releases, 2);

        pacer.submit(b"ccc", 0, 3).unwrap();
        let mut again = Vec::new();
        pacer
            .apply_due(120_000_000, &mut |bytes, _, _| again.push(bytes.to_vec()))
            .unwrap();
        assert_eq!(again, vec![b"ccc".to_vec()]);
    }

    #[test]
    fn poll_batch_matches_the_c_drain() {
        // The C arc_poll bounds drain PASSES, and one pass releases every
        // due entry (arc_drain is unbounded), so a batch of two still
        // releases the whole due set in one call.
        let mut pacer = Pacer::with_batch(ArcParams::default(), 8, 16, 2).unwrap();
        for index in 0..5u64 {
            pacer.submit(b"x", 0, index).unwrap();
        }
        let mut seen = 0;
        assert_eq!(
            pacer
                .apply_due(60_000_000, &mut |_, _, _| seen += 1)
                .unwrap(),
            5
        );
        assert_eq!(
            pacer
                .apply_due(60_000_000, &mut |_, _, _| seen += 1)
                .unwrap(),
            0
        );
        assert_eq!(seen, 5);
    }

    #[test]
    fn discard_releases_slots_without_applying() {
        let mut pacer = Pacer::new(ArcParams::default(), 4, 16).unwrap();
        pacer.submit(b"a", 0, 0).unwrap();
        pacer.submit(b"b", 0, 1).unwrap();
        pacer.discard_all();
        assert_eq!(pacer.free_slots(), 4);
        assert_eq!(pacer.in_flight(), 0);
        assert_eq!(
            pacer
                .apply_due(1_000_000_000, &mut |_, _, _| panic!("discarded"))
                .unwrap(),
            0
        );
        // The slot bytes are reusable after a discard.
        pacer.submit(b"c", 0, 2).unwrap();
        assert_eq!(
            pacer
                .apply_due(1_000_000_000, &mut |bytes, _, _| assert_eq!(bytes, b"c"))
                .unwrap(),
            1
        );
    }

    #[test]
    fn flush_ready_delivers_future_entries() {
        let mut pacer = Pacer::new(ArcParams::default(), 4, 16).unwrap();
        pacer.submit(b"future", 0, 1_000_000_000).unwrap();
        pacer.flush_ready(10);
        assert_eq!(
            pacer
                .apply_due(10, &mut |bytes, _, _| assert_eq!(bytes, b"future"))
                .unwrap(),
            1
        );
    }

    #[test]
    fn rejects_oversize_and_invalid_capacity() {
        let mut pacer = Pacer::new(ArcParams::default(), 2, 4).unwrap();
        assert_eq!(pacer.submit(b"12345", 0, 0), Err("entry too large"));
        assert!(Pacer::new(ArcParams::default(), 2, 0).is_err());
        assert!(Pacer::new(ArcParams::default(), 0, 4).is_err());
        assert!(Pacer::new(ArcParams::default(), 1, 4).is_err());
        assert!(Pacer::new(ArcParams::default(), 3, 4).is_err());
    }
}
