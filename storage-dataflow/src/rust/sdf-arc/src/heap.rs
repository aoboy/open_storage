//! ARC release-queue ordering (W6.18 slice).
//!
//! Mirrors the C min-heap key: `(T_n, seq)` with submit order as the stable
//! tie-break. The queue stores its releases in a buffer supplied at
//! construction: an owned `Box` for the in-process users, or caller-provided
//! bytes for the placed FFI pacer (so no allocation survives without a
//! destroy entry).

use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Release {
    pub t_n: u64,
    pub t_deadline: u64,
    pub block_n: u64,
    pub s_n: u64,
    pub a_n: u64,
    pub seq: u64,
    pub len: u32,
    pub slot: u32,
    pub parked: bool,
}

fn less(a: &Release, b: &Release) -> bool {
    (a.t_n, a.seq) < (b.t_n, b.seq)
}

pub struct ReleaseQueue {
    ptr: *mut Release,
    capacity: usize,
    len: usize,
    /// Keeps owned storage alive; `None` when the caller provides the buffer.
    _owned: Option<Box<[Release]>>,
}

impl ReleaseQueue {
    pub fn new(capacity: usize) -> Self {
        let mut data = vec![Release::default(); capacity].into_boxed_slice();
        let ptr = data.as_mut_ptr();
        Self {
            ptr,
            capacity,
            len: 0,
            _owned: Some(data),
        }
    }

    /// # Safety
    /// `ptr` must point to `capacity` writable `Release` slots that outlive
    /// this queue.
    pub(crate) unsafe fn from_raw(ptr: *mut Release, capacity: usize) -> Self {
        Self {
            ptr,
            capacity,
            len: 0,
            _owned: None,
        }
    }

    fn elements(&self) -> &[Release] {
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }

    fn elements_mut(&mut self) -> &mut [Release] {
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
    }

    fn element(&self, index: usize) -> &Release {
        unsafe { &*self.ptr.add(index) }
    }

    fn swap(&mut self, a: usize, b: usize) {
        unsafe {
            std::ptr::swap(self.ptr.add(a), self.ptr.add(b));
        }
    }

    fn sift_up(&mut self, mut index: usize) {
        while index > 0 {
            let parent = (index - 1) / 2;
            if less(self.element(index), self.element(parent)) {
                self.swap(index, parent);
                index = parent;
            } else {
                break;
            }
        }
    }

    fn sift_down(&mut self, mut index: usize) {
        loop {
            let left = index * 2 + 1;
            if left >= self.len {
                break;
            }
            let right = left + 1;
            let child = if right < self.len && less(self.element(right), self.element(left)) {
                right
            } else {
                left
            };
            if less(self.element(child), self.element(index)) {
                self.swap(child, index);
                index = child;
            } else {
                break;
            }
        }
    }

    fn heapify(&mut self) {
        for index in (0..self.len / 2).rev() {
            self.sift_down(index);
        }
    }

    pub fn push(&mut self, release: Release) -> Result<(), &'static str> {
        if self.capacity == 0 || self.len >= self.capacity {
            return Err("release queue full");
        }
        let index = self.len;
        unsafe {
            *self.ptr.add(index) = release;
        }
        self.len += 1;
        self.sift_up(index);
        Ok(())
    }

    pub fn pop(&mut self) -> Option<Release> {
        if self.len == 0 {
            return None;
        }
        let top = *self.element(0);
        self.len -= 1;
        if self.len > 0 {
            let last = *self.element(self.len);
            unsafe {
                *self.ptr = last;
            }
            self.sift_down(0);
        }
        Some(top)
    }

    pub fn peek_t_n(&self) -> Option<u64> {
        if self.len == 0 {
            None
        } else {
            Some(self.element(0).t_n)
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }

    pub fn drain(&mut self) -> impl Iterator<Item = Release> + '_ {
        std::iter::from_fn(move || self.pop())
    }

    /// Re-key every queued release for immediate delivery (the kill path
    /// preserves submit order because `T_n` ties resolve on `seq`).
    pub fn flush_ready(&mut self, now_ns: u64) {
        for release in self.elements_mut() {
            release.t_n = now_ns;
            release.t_deadline = now_ns;
            release.parked = false;
        }
        self.heapify();
    }

    pub fn min_predecessor_t_n(&self, block_n: u64) -> Option<u64> {
        self.elements()
            .iter()
            .filter(|release| release.block_n + 1 == block_n)
            .map(|release| release.t_n)
            .min()
    }

    pub fn wake_successor(&mut self, block_n: u64, now_ns: u64) -> bool {
        let mut woken = false;
        for release in self.elements_mut() {
            if release.block_n == block_n && release.parked && release.t_n > now_ns {
                release.t_n = now_ns;
                release.parked = false;
                woken = true;
            }
        }
        if woken {
            self.heapify();
        }
        woken
    }
}

impl Ord for Release {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.t_n, self.seq).cmp(&(other.t_n, other.seq))
    }
}

impl PartialOrd for Release {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(t_n: u64, seq: u64, block_n: u64) -> Release {
        Release {
            t_n,
            t_deadline: t_n + 1_000,
            block_n,
            s_n: 0,
            a_n: 0,
            seq,
            len: 64,
            slot: block_n as u32,
            parked: false,
        }
    }

    #[test]
    fn pops_by_t_n_then_seq() {
        let mut queue = ReleaseQueue::new(8);
        queue.push(release(20, 0, 2)).unwrap();
        queue.push(release(10, 1, 1)).unwrap();
        queue.push(release(10, 0, 0)).unwrap();
        queue.push(release(5, 5, 5)).unwrap();

        let order: Vec<u64> = std::iter::from_fn(|| queue.pop())
            .map(|item| item.block_n)
            .collect();
        assert_eq!(order, [5, 0, 1, 2]);
        assert!(queue.is_empty());
    }

    #[test]
    fn capacity_and_peek() {
        let mut queue = ReleaseQueue::new(1);
        assert_eq!(queue.peek_t_n(), None);
        queue.push(release(7, 0, 0)).unwrap();
        assert_eq!(queue.peek_t_n(), Some(7));
        assert!(queue.push(release(8, 1, 1)).is_err());
        queue.clear();
        assert_eq!(queue.len(), 0);
    }

    #[test]
    fn random_insert_order_preserves_key_order() {
        let mut queue = ReleaseQueue::new(256);
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        for seq in 0..128u64 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            queue.push(release(state % 97, seq, seq)).unwrap();
        }
        let mut previous = None;
        while let Some(item) = queue.pop() {
            if let Some((t_n, seq)) = previous {
                assert!((t_n, seq) < (item.t_n, item.seq));
            }
            previous = Some((item.t_n, item.seq));
        }
    }

    #[test]
    fn flush_ready_releases_in_submit_order() {
        let mut queue = ReleaseQueue::new(4);
        queue.push(release(20, 0, 2)).unwrap();
        queue.push(release(30, 1, 0)).unwrap();
        queue.push(release(40, 2, 1)).unwrap();
        queue.flush_ready(5);
        let order: Vec<u64> = queue.drain().map(|item| item.block_n).collect();
        assert_eq!(order, [2, 0, 1]);
    }
}
