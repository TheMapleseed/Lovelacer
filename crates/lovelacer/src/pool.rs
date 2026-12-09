//! Static resource pools (Ada featureset F3).

use crate::error::{Error, Result};

/// Fixed-capacity pool of slots (no heap growth after create).
pub struct StaticPool<T, const N: usize> {
    slots: [Option<T>; N],
    used: usize,
}

impl<T, const N: usize> StaticPool<T, N> {
    /// Empty pool.
    pub const fn new() -> Self {
        Self {
            slots: [const { None }; N],
            used: 0,
        }
    }

    /// Capacity ``N``.
    pub const fn capacity() -> usize {
        N
    }

    /// Occupied slots.
    pub fn len(&self) -> usize {
        self.used
    }

    /// Whether the pool is empty.
    pub fn is_empty(&self) -> bool {
        self.used == 0
    }

    /// Whether the pool is full.
    pub fn is_full(&self) -> bool {
        self.used >= N
    }

    /// Insert into the first free slot; returns the slot index.
    pub fn alloc(&mut self, value: T) -> Result<usize> {
        let mut index = 0usize;
        while index < N {
            if self.slots[index].is_none() {
                self.slots[index] = Some(value);
                self.used = self.used.saturating_add(1);
                return Ok(index);
            }
            index = index.saturating_add(1);
        }
        Err(Error::InvalidArgument(format!(
            "static pool full (capacity {N})"
        )))
    }

    /// Take the value at `index`, freeing the slot.
    pub fn free(&mut self, index: usize) -> Result<T> {
        if index >= N {
            return Err(Error::InvalidArgument(format!(
                "static pool index {index} out of range"
            )));
        }
        match self.slots[index].take() {
            Some(value) => {
                self.used = self.used.saturating_sub(1);
                Ok(value)
            }
            None => Err(Error::InvalidArgument(format!(
                "static pool slot {index} is empty"
            ))),
        }
    }

    /// Borrow the value at `index`.
    pub fn get(&self, index: usize) -> Result<&T> {
        if index >= N {
            return Err(Error::InvalidArgument(format!(
                "static pool index {index} out of range"
            )));
        }
        self.slots[index]
            .as_ref()
            .ok_or_else(|| Error::InvalidArgument(format!("static pool slot {index} is empty")))
    }

    /// Mutably borrow the value at `index`.
    pub fn get_mut(&mut self, index: usize) -> Result<&mut T> {
        if index >= N {
            return Err(Error::InvalidArgument(format!(
                "static pool index {index} out of range"
            )));
        }
        self.slots[index]
            .as_mut()
            .ok_or_else(|| Error::InvalidArgument(format!("static pool slot {index} is empty")))
    }
}

impl<T, const N: usize> Default for StaticPool<T, N> {
    fn default() -> Self {
        Self::new()
    }
}
