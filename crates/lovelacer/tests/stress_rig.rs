//! Lovelacer stress / battering rig.
//!
//! Aggressive correctness under load for heal paths, concurrency, and
//! capacity bounds. Default suite should finish in a few seconds.
//!
//! ```text
//! cargo test -p lovelacer --test stress_rig
//! cargo test -p lovelacer --test stress_rig -- --ignored   # soak
//! ```
//!
//! Docs: ``docs/stress_testing.rst``

#![allow(missing_docs)]
#![allow(clippy::expect_used)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::panic)]

#[path = "stress_mods/common.rs"]
mod common;
#[path = "stress_mods/concurrency.rs"]
mod concurrency;
#[path = "stress_mods/fdir.rs"]
mod fdir;
#[path = "stress_mods/heal.rs"]
mod heal;
#[path = "stress_mods/soak.rs"]
mod soak;
#[path = "stress_mods/self_heal_stress.rs"]
mod self_heal_stress;
#[path = "stress_mods/subprocess.rs"]
mod subprocess;

use std::time::Instant;

#[test]
fn stress_suite_banner() {
    let start = Instant::now();
    println!(
        "lovelacer stress_rig: threads_hint={} (default battery + ignored soak)",
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
    );
    assert!(start.elapsed().as_secs() < 5);
}
