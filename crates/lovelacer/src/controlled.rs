//! Controlled types — Initialize / Adjust / Finalize (Ada featureset B7).

use crate::error::{Error, Result};

/// Ada-style controlled lifecycle hooks for a value.
pub trait Controlled: Sized {
    /// Called when a controlled object is created.
    fn initialize(&mut self) -> Result<()>;
    /// Called when a controlled object is copied/adjusted.
    fn adjust(&mut self) -> Result<()>;
    /// Called when a controlled object leaves scope.
    fn finalize(&mut self) -> Result<()>;
}

/// RAII wrapper that runs Initialize on create and Finalize on drop.
pub struct ControlledBox<T: Controlled> {
    value: Option<T>,
}

impl<T: Controlled> ControlledBox<T> {
    /// Construct and initialize.
    pub fn new(mut value: T) -> Result<Self> {
        value.initialize()?;
        Ok(Self { value: Some(value) })
    }

    /// Borrow the inner value.
    pub fn get(&self) -> Result<&T> {
        self.value
            .as_ref()
            .ok_or_else(|| Error::Internal("controlled value already taken".into()))
    }

    /// Mutably borrow the inner value.
    pub fn get_mut(&mut self) -> Result<&mut T> {
        self.value
            .as_mut()
            .ok_or_else(|| Error::Internal("controlled value already taken".into()))
    }

    /// Explicit finalize (also runs on drop if still present).
    pub fn finalize_now(mut self) -> Result<()> {
        if let Some(mut value) = self.value.take() {
            value.finalize()?;
        }
        Ok(())
    }
}

impl<T: Controlled + Clone> ControlledBox<T> {
    /// Clone + Adjust (Ada controlled assignment/adjust path).
    pub fn adjusted_clone(&self) -> Result<Self> {
        let mut cloned = self.get()?.clone();
        cloned.adjust()?;
        Ok(Self {
            value: Some(cloned),
        })
    }
}

impl<T: Controlled> Drop for ControlledBox<T> {
    fn drop(&mut self) {
        if let Some(mut value) = self.value.take() {
            if let Err(err) = value.finalize() {
                eprintln!("lovelacer: Controlled finalize failed: {err}");
            }
        }
    }
}
