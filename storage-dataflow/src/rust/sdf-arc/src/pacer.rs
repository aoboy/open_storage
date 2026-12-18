//! ARC slab and apply boundary (W6.18 slice).
//!
//! Owns caller payload storage and invokes an apply callback exactly once per
//! released entry. Storage is allocated at construction and reused, so the
//! submit/apply path never allocates. The pacer is either owned (boxed arrays
//! plus a boxed release queue) or placed into caller-provided bytes sized by
//! [`Pacer::arrays_size`] — the placed form has no destroy entry, so every
//! dynamic array must live in that buffer.

use crate::heap::{Release, ReleaseQueue};
use crate::scheduler::{Scheduler, SchedulerStats};
use crate::{ArcMode, ArcParams, Schedule};

/// Minimum capacity the C ABI accepts: a power of two >= 2.
fn valid_capacity(capacity: usize) -> bool {
    capacity >= 2 && capacity.is_power_of_two()
}

fn align_up(value: usize, align: usize) -> usize {
    (value + (align - 1)) & !(align - 1)
}

/// Boxed storage kept alive by an owned pacer; `None` for placed pacers.
#[derive(Default)]
struct OwnedPacer {
    _slots: Option<Box<[u8]>>,
    _lens: Option<Box<[u32]>>,
    _used: Option<Box<[u8]>>,
    _free: Option<Box<[u32]>>,
    _block_slots: Option<Box<[u32]>>,
}

pub struct Pacer {
    scheduler: Scheduler,
    slots: *mut u8,
    lens: *mut u32,
    used: *mut u8,
    free: *mut u32,
    free_len: usize,
    block_slots: *mut u32,
    entry_max: usize,
    capacity: usize,
    batch_max: usize,
    _owned: OwnedPacer,
}

// SAFETY: the raw pointers only reference storage owned by this pacer (boxed
// arrays or caller bytes that outlive it). Access requires `&mut self`, so
// moving the pacer between threads cannot alias an active borrow.
unsafe impl Send for Pacer {}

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
        let slab_bytes = capacity
            .checked_mul(entry_max)
            .ok_or("configuration too large")?;
        let mut slots = vec![0u8; slab_bytes].into_boxed_slice();
        let slots_ptr = slots.as_mut_ptr();
        let mut lens = vec![0u32; capacity].into_boxed_slice();
        let lens_ptr = lens.as_mut_ptr();
        let mut used = vec![0u8; capacity].into_boxed_slice();
        let used_ptr = used.as_mut_ptr();
        let mut free = (0..capacity as u32)
            .rev()
            .collect::<Vec<_>>()
            .into_boxed_slice();
        let free_ptr = free.as_mut_ptr();
        let mut block_slots = vec![u32::MAX; capacity].into_boxed_slice();
        let blocks_ptr = block_slots.as_mut_ptr();
        let scheduler = Scheduler::new(params, capacity)?;
        Ok(Self {
            scheduler,
            slots: slots_ptr,
            lens: lens_ptr,
            used: used_ptr,
            free: free_ptr,
            free_len: capacity,
            block_slots: blocks_ptr,
            entry_max,
            capacity,
            batch_max: if batch_max == 0 { 64 } else { batch_max },
            _owned: OwnedPacer {
                _slots: Some(slots),
                _lens: Some(lens),
                _used: Some(used),
                _free: Some(free),
                _block_slots: Some(block_slots),
            },
        })
    }

    /// Bytes of dynamic storage a placed pacer needs after its own state.
    pub fn arrays_size(capacity: usize, entry_max: usize) -> Option<usize> {
        let mut offset = capacity.checked_mul(std::mem::size_of::<Release>())?;
        offset = offset.checked_add(capacity.checked_mul(entry_max)?)?;
        offset = align_up(offset, 4);
        offset = offset.checked_add(capacity.checked_mul(std::mem::size_of::<u32>())?)?;
        offset = offset.checked_add(capacity)?;
        offset = align_up(offset, 4);
        offset = offset.checked_add(capacity.checked_mul(std::mem::size_of::<u32>())?)?;
        offset = offset.checked_add(capacity.checked_mul(std::mem::size_of::<u32>())?)?;
        Some(align_up(offset, 8))
    }

    /// # Safety
    /// `arrays` must point to `arrays_size(capacity, entry_max)` writable bytes,
    /// aligned to 8, that outlive the returned pacer. The buffer is not freed
    /// by the pacer; the caller owns it and never initializes it twice.
    pub unsafe fn place(
        arrays: *mut u8,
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
        Self::arrays_size(capacity, entry_max).ok_or("configuration too large")?;
        // SAFETY: the caller guarantees the buffer size, alignment, and lifetime.
        unsafe {
            let mut offset = capacity * std::mem::size_of::<Release>();
            let heap_ptr = arrays as *mut Release;
            let slots_ptr = arrays.add(offset);
            offset += capacity * entry_max;
            offset = align_up(offset, 4);
            let lens_ptr = arrays.add(offset) as *mut u32;
            offset += capacity * std::mem::size_of::<u32>();
            let used_ptr = arrays.add(offset);
            offset += capacity;
            offset = align_up(offset, 4);
            let free_ptr = arrays.add(offset) as *mut u32;
            offset += capacity * std::mem::size_of::<u32>();
            let blocks_ptr = arrays.add(offset) as *mut u32;

            for index in 0..capacity {
                *lens_ptr.add(index) = 0;
                *used_ptr.add(index) = 0;
                *free_ptr.add(index) = (capacity - 1 - index) as u32;
                *blocks_ptr.add(index) = u32::MAX;
            }
            let queue = ReleaseQueue::from_raw(heap_ptr, capacity);
            let scheduler = Scheduler::with_queue(params, queue)?;
            Ok(Self {
                scheduler,
                slots: slots_ptr,
                lens: lens_ptr,
                used: used_ptr,
                free: free_ptr,
                free_len: capacity,
                block_slots: blocks_ptr,
                entry_max,
                capacity,
                batch_max: if batch_max == 0 { 64 } else { batch_max },
                _owned: OwnedPacer::default(),
            })
        }
    }

    pub fn submit(&mut self, entry: &[u8], s_n: u64, a_n: u64) -> Result<Schedule, &'static str> {
        if entry.len() > self.entry_max {
            return Err("entry too large");
        }
        if self.free_len == 0 {
            return Err("slab full");
        }
        self.free_len -= 1;
        let slot = unsafe { *self.free.add(self.free_len) } as usize;
        let len = entry.len();
        unsafe {
            std::ptr::copy_nonoverlapping(
                entry.as_ptr(),
                self.slots.add(slot * self.entry_max),
                len,
            );
            *self.lens.add(slot) = len as u32;
            *self.used.add(slot) = 1;
        }
        match self.scheduler.submit_with_slot(s_n, a_n, len, slot as u32) {
            Ok(schedule) => {
                let index = schedule.block_n as usize % self.capacity;
                unsafe {
                    *self.block_slots.add(index) = slot as u32;
                }
                Ok(schedule)
            }
            Err(error) => {
                unsafe {
                    *self.used.add(slot) = 0;
                }
                self.free_len += 1;
                unsafe {
                    *self.free.add(self.free_len - 1) = slot as u32;
                }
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
        let slot = unsafe { *self.block_slots.add(index) };
        if slot == u32::MAX || unsafe { *self.used.add(slot as usize) } == 0 {
            return Err("unknown block");
        }
        let slot = slot as usize;
        let len = unsafe { *self.lens.add(slot) } as usize;
        // SAFETY: `used[slot]` is set and the slot bytes were copied at submit.
        let bytes =
            unsafe { std::slice::from_raw_parts(self.slots.add(slot * self.entry_max), len) };
        apply(bytes);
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
        let slots = self.slots;
        let lens = self.lens;
        let used = self.used;
        let free = self.free;
        let free_len = &mut self.free_len;
        let entry_max = self.entry_max;
        let batch_max = self.batch_max;
        let mut total = 0usize;
        while total < batch_max {
            let released = self
                .scheduler
                .drain_with(now_ns, usize::MAX, &mut |release| {
                    let slot = release.slot as usize;
                    let len = unsafe { *lens.add(slot) } as usize;
                    // SAFETY: the slot is live until this callback returns.
                    let bytes =
                        unsafe { std::slice::from_raw_parts(slots.add(slot * entry_max), len) };
                    apply(bytes, &release, now_ns);
                    unsafe {
                        *used.add(slot) = 0;
                        *free.add(*free_len) = release.slot;
                    }
                    *free_len += 1;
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
        let used = self.used;
        let free = self.free;
        let free_len = &mut self.free_len;
        self.scheduler.discard_with(&mut |release| {
            unsafe {
                *used.add(release.slot as usize) = 0;
                *free.add(*free_len) = release.slot;
            }
            *free_len += 1;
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
        self.free_len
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

    #[test]
    fn placed_pacer_uses_only_caller_memory() {
        let capacity = 4;
        let entry_max = 16;
        let size = Pacer::arrays_size(capacity, entry_max).unwrap();
        let mut arena = vec![0u64; size / 8];
        let mut pacer = unsafe {
            Pacer::place(
                arena.as_mut_ptr() as *mut u8,
                ArcParams::default(),
                capacity,
                entry_max,
                0,
            )
            .unwrap()
        };
        pacer.submit(b"placed", 0, 0).unwrap();
        pacer.submit(b"x", 0, 1).unwrap();
        let mut seen = Vec::new();
        assert_eq!(
            pacer
                .apply_due(60_000_000, &mut |bytes, _, _| seen.push(bytes.to_vec()))
                .unwrap(),
            2
        );
        assert_eq!(seen, vec![b"placed".to_vec(), b"x".to_vec()]);
        assert_eq!(pacer.free_slots(), capacity);
        assert_eq!(pacer.stats().releases, 2);
    }
}
