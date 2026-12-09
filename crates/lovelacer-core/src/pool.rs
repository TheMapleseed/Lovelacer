//! Static slot pool (no_std).

/// Fixed-capacity pool (no allocator).
pub struct CoreStaticPool<T, const N: usize> {
    slots: [Option<T>; N],
    used: usize,
}

impl<T, const N: usize> CoreStaticPool<T, N> {
    /// Empty pool.
    pub const fn new() -> Self {
        Self {
            slots: [const { None }; N],
            used: 0,
        }
    }

    /// Capacity.
    pub const fn capacity() -> usize {
        N
    }

    /// Occupied count.
    pub const fn len(&self) -> usize {
        self.used
    }

    /// Empty check.
    pub const fn is_empty(&self) -> bool {
        self.used == 0
    }

    /// Full check.
    pub const fn is_full(&self) -> bool {
        self.used >= N
    }

    /// Insert into first free slot.
    pub fn alloc(&mut self, value: T) -> Result<usize, T> {
        let mut index = 0usize;
        while index < N {
            if self.slots[index].is_none() {
                self.slots[index] = Some(value);
                self.used = self.used.saturating_add(1);
                return Ok(index);
            }
            index = index.saturating_add(1);
        }
        Err(value)
    }

    /// Free slot `index`.
    pub fn free(&mut self, index: usize) -> Option<T> {
        if index >= N {
            return None;
        }
        let value = self.slots[index].take()?;
        self.used = self.used.saturating_sub(1);
        Some(value)
    }

    /// Borrow slot.
    pub fn get(&self, index: usize) -> Option<&T> {
        if index >= N {
            return None;
        }
        self.slots[index].as_ref()
    }
}

impl<T, const N: usize> Default for CoreStaticPool<T, N> {
    fn default() -> Self {
        Self::new()
    }
}
