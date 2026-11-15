//! Decoded entries' buffers, used again: a large buffer newly allocated comes from the
//! operating system as pages faulted in and zeroed one by one, which took a third of
//! the time decoding a zone's textures (docs/BASELINE.md). [`Pixels`] hands its buffer
//! back to its [`Pool`] when dropped, for the next entry decoded.

use std::ops::Deref;
use std::sync::{Arc, Mutex};

/// Buffers smaller than this aren't kept: the allocator reuses its own small blocks.
pub const SMALLEST: usize = 256 << 10;

/// Buffers handed back and not yet taken again, up to `limit` bytes of them.
#[derive(Debug)]
pub struct Pool {
    free: Mutex<Vec<Vec<u8>>>,
    limit: usize,
}

impl Pool {
    /// A pool keeping up to `limit` bytes of buffers.
    pub fn new(limit: usize) -> Arc<Self> {
        Arc::new(Self {
            free: Mutex::new(Vec::new()),
            limit,
        })
    }

    /// An empty buffer for `len` bytes: the smallest kept one that holds them and is
    /// no more than twice as large, or a new one.
    pub fn take(&self, len: usize) -> Vec<u8> {
        if len >= SMALLEST
            && let Ok(mut free) = self.free.lock()
        {
            let best = (free.iter().enumerate())
                .filter(|(_, b)| (len..=len.saturating_mul(2)).contains(&b.capacity()))
                .min_by_key(|(_, b)| b.capacity())
                .map(|(i, _)| i);
            if let Some(i) = best {
                let mut buffer = free.swap_remove(i);
                buffer.clear();
                return buffer;
            }
        }
        Vec::with_capacity(len)
    }

    /// Keeps `buffer` for [`Pool::take`] if it is large enough to be worth it and the
    /// pool has room; the smallest kept ones make room for a larger one.
    fn give(&self, buffer: Vec<u8>) {
        if buffer.capacity() < SMALLEST || buffer.capacity() > self.limit {
            return;
        }
        let Ok(mut free) = self.free.lock() else {
            return;
        };
        free.push(buffer);
        free.sort_by_key(|b| std::cmp::Reverse(b.capacity()));
        let mut held = 0;
        free.retain(|b| {
            let keep = held + b.capacity() <= self.limit;
            held += if keep { b.capacity() } else { 0 };
            keep
        });
    }

    /// How many bytes of buffers the pool keeps.
    pub fn held(&self) -> usize {
        self.free
            .lock()
            .map_or(0, |f| f.iter().map(Vec::capacity).sum())
    }
}

/// A decoded entry's bytes, its buffer handed back to its pool when dropped.
#[derive(Debug, Default)]
pub struct Pixels {
    data: Vec<u8>,
    pool: Option<Arc<Pool>>,
}

impl Pixels {
    /// `data`, to go back to `pool` when dropped.
    pub fn pooled(data: Vec<u8>, pool: &Arc<Pool>) -> Self {
        Self {
            data,
            pool: Some(Arc::clone(pool)),
        }
    }

    /// The bytes, no longer going back to a pool.
    pub fn into_vec(mut self) -> Vec<u8> {
        self.pool = None;
        std::mem::take(&mut self.data)
    }
}

impl From<Vec<u8>> for Pixels {
    fn from(data: Vec<u8>) -> Self {
        Self { data, pool: None }
    }
}

impl Deref for Pixels {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.data
    }
}

impl PartialEq for Pixels {
    fn eq(&self, other: &Self) -> bool {
        self.data == other.data
    }
}

impl Drop for Pixels {
    fn drop(&mut self) {
        if let Some(pool) = self.pool.take() {
            pool.give(std::mem::take(&mut self.data));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropped_buffer_is_taken_again_for_a_size_it_fits() {
        let pool = Pool::new(16 << 20);
        let mut data = pool.take(1 << 20);
        data.resize(1 << 20, 7);
        let at = data.as_ptr();
        drop(Pixels::pooled(data, &pool));
        assert_eq!(pool.held(), 1 << 20);
        // Too small for it, then more than twice too large: new buffers.
        let (larger, smaller) = (pool.take(2 << 20), pool.take(SMALLEST));
        assert!(larger.as_ptr() != at && smaller.as_ptr() != at);
        assert_eq!(pool.held(), 1 << 20);
        let again = pool.take(600 << 10);
        assert_eq!((again.as_ptr(), again.len()), (at, 0));
        assert_eq!(pool.held(), 0);
    }

    #[test]
    fn the_pool_keeps_the_largest_up_to_its_limit_and_no_small_ones() {
        let pool = Pool::new(3 << 20);
        for mib in [1, 2, 1, 3] {
            drop(Pixels::pooled(Vec::with_capacity(mib << 20), &pool));
        }
        drop(Pixels::pooled(Vec::with_capacity(1000), &pool));
        assert_eq!(pool.held(), 3 << 20);
        let bytes: Vec<u8> = Pixels::pooled(vec![1, 2, 3], &pool).into_vec();
        assert_eq!(bytes, [1, 2, 3]);
    }
}
