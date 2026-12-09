Ada-style featureset checklist
==============================

Tracking list for a full Ada-inspired reliability featureset in Lovelacer.
Status values:

* **done** — implemented and covered by the Ada test rig
* **partial** — usable subset; gaps listed under the item
* **todo** — not implemented; rig has a scaffold / ``#[ignore]`` test

Mechanical coverage lives in:

* ``crates/lovelacer/tests/ada_rig.rs`` — rig entry + matrix tests
* ``crates/lovelacer/tests/ada_rig_mods/`` — per-area suites and scaffolds
* ``crates/lovelacer/tests/ada_rig_mods/status.rs`` — ``FeatureStatus`` matrix

Run implemented coverage::

   cargo test -p lovelacer --test ada_rig

List backlog scaffolds (they stay ``#[ignore]`` until implemented)::

   cargo test -p lovelacer --test ada_rig -- --list | rg ignored

Force-run backlog scaffolds (expected to **fail** until each feature lands)::

   cargo test -p lovelacer --test ada_rig -- --ignored

Print the matrix summary::

   cargo test -p lovelacer --test ada_rig print_featureset_summary -- --nocapture

When implementing a checklist item: remove ``#[ignore]``, replace the
``panic!("implement …")`` body with real assertions, and flip the row in
``ada_rig_mods/status.rs`` plus this checklist.

A. Contracts (Ada 2012 DbC)
---------------------------

* [partial] ``A1`` Precondition hooks — basic ``UnitContract::precondition``
* [partial] ``A2`` Postcondition hooks — basic ``UnitContract::postcondition``
* [partial] ``A3`` Invariants — basic unit invariant fn (not type invariants)
* [partial] ``A4`` Recovery handlers — ``UnitContract::recovery``
* [todo] ``A5`` Constrained subtypes / range predicates
* [todo] ``A6`` ``'Old`` / ``'Result`` style contract values
* [todo] ``A7`` Contract cases (disjoint requirement sets)
* [todo] ``A8`` Class-wide / interface contracts
* [todo] ``A9`` Quantified expressions in predicates

B. Runtime checks and faults
----------------------------

* [partial] ``B1`` Generic ``Fault`` / ``FaultKind`` model
* [todo] ``B2`` Ada-shaped taxonomy: ``Constraint_Error``
* [todo] ``B3`` ``Program_Error``
* [todo] ``B4`` ``Storage_Error``
* [todo] ``B5`` ``Tasking_Error``
* [todo] ``B6`` Structured handlers with cleanup ordering
* [todo] ``B7`` Controlled types (``Initialize`` / ``Adjust`` / ``Finalize``)

C. Tasking and protected objects
--------------------------------

* [partial] ``C1`` Process-level isolation (subprocess supervisor)
* [partial] ``C2`` Restart budget + terminal policies
* [partial] ``C3`` Restart rate window (OTP-style)
* [todo] ``C4`` In-process supervised tasks
* [todo] ``C5`` Protected objects (mutual exclusion + entries)
* [todo] ``C6`` Abort / ATC (asynchronous transfer of control)
* [todo] ``C7`` Timed entry calls / selective accepts
* [todo] ``C8`` Ravenscar-profile subset

D. Recovery and FDIR patterns
-----------------------------

* [done] ``D1`` Kill-and-restart supervisor
* [done] ``D2`` Checkpoint / rollback
* [done] ``D3`` Binary integrity restore
* [done] ``D4`` Self-heal of on-disk image/config
* [todo] ``D5`` Randell recovery blocks (primary + alternates + acceptance)
* [todo] ``D6`` N-version execution
* [todo] ``D7`` Periodic health monitors
* [todo] ``D8`` Fault history / telemetry log
* [todo] ``D9`` Mode management (nominal / degraded / safe)

E. Host and language surfaces
-----------------------------

* [done] ``E1`` Rust crate API
* [partial] ``E2`` C ABI + smoke test
* [todo] ``E3`` Ada binding (thick/thin) for GNAT hosts
* [partial] ``E4`` KDL configuration
* [todo] ``E5`` Feature-complete C/Ada example applications

F. Flight / assurance
---------------------

* [partial] ``F1`` NASA-style rustfmt/clippy floor (host)
* [todo] ``F2`` ``no_std`` / no-alloc ``lovelacer-core``
* [todo] ``F3`` Static resource pools
* [todo] ``F4`` SPARK-like AORTE / formal subset story
* [todo] ``F5`` CI matrix: fmt + clippy + ada_rig + ignored backlog report

G. Test rig itself
------------------

* [done] ``G1`` Ada rig inventory + status matrix test
* [done] ``G2`` Implemented-feature suites wired into ``ada_rig``
* [partial] ``G3`` Ignored scaffolds for every ``todo`` id
* [todo] ``G4`` Coverage report tying checklist ids → test names in CI

How to advance an item
----------------------

1. Flip the checklist marker from ``todo``/``partial`` → ``done`` (or narrow partial).
2. Move the matching ``ada_rig`` test from ``#[ignore]`` to active assertions.
3. Update ``FeatureStatus`` in ``tests/ada_rig_mods/status.rs``.
4. Keep ``cargo test -p lovelacer --test ada_rig`` green.

Related
-------

* `self_heal.rst <self_heal.rst>`_
* `compliance_checklist.rst <compliance_checklist.rst>`_
* `architecture.rst <architecture.rst>`_
