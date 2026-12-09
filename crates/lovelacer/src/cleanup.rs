//! Structured cleanup / scope guards (Ada featureset B6 subset).

/// Runs a cleanup closure when dropped (LIFO when stacked).
///
/// Maps to Ada deferred finalization for a single scope. Nest guards for
/// Finalize ordering (inner drops first).
pub struct ScopeGuard<F>
where
    F: FnOnce(),
{
    cleanup: Option<F>,
}

impl<F> ScopeGuard<F>
where
    F: FnOnce(),
{
    /// Create a guard that will run `cleanup` on drop.
    pub fn new(cleanup: F) -> Self {
        Self {
            cleanup: Some(cleanup),
        }
    }

    /// Disarm the guard so cleanup does not run.
    pub fn disarm(mut self) {
        self.cleanup = None;
    }
}

impl<F> Drop for ScopeGuard<F>
where
    F: FnOnce(),
{
    fn drop(&mut self) {
        if let Some(cleanup) = self.cleanup.take() {
            cleanup();
        }
    }
}
