Reliability featureset checklist
================================

Tracking list for the Ada-**inspired** reliability featureset in Lovelacer
(implemented for **Rust** and **C** hosts — not an Ada language product).
Status values:

* **done** — implemented and covered by the Ada test rig
* **partial** — usable subset; gaps listed under the item
* **todo** — not implemented; rig has a scaffold / ``#[ignore]`` test

Mechanical coverage lives in:

* ``crates/lovelacer/tests/ada_rig.rs`` — rig entry + matrix tests
* ``crates/lovelacer/tests/ada_rig_mods/`` — per-area suites and scaffolds
* ``crates/lovelacer/tests/ada_rig_mods/status.rs`` — ``FeatureStatus`` matrix
* ``crates/lovelacer/tests/stress_rig.rs`` — load / contention / capacity battering
  (see `stress_testing.rst <stress_testing.rst>`_)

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

* [done] ``A1`` Precondition hooks — ``UnitContract::precondition``
* [done] ``A2`` Postcondition hooks — ``UnitContract::postcondition``
* [done] ``A3`` Invariants — unit invariant fn
* [done] ``A4`` Recovery handlers — ``UnitContract::recovery``
* [done] ``A5`` Constrained subtypes / range predicates (``RangeI64`` / ``RangeU64``)
* [done] ``A6`` ``'Old`` / ``'Result`` style contract values
* [done] ``A7`` Contract cases (disjoint requirement sets)
* [done] ``A8`` Class-wide / interface contracts
* [done] ``A9`` Quantified expressions in predicates

B. Runtime checks and faults
----------------------------

* [done] ``B1`` Generic ``Fault`` / ``FaultKind`` model
* [done] ``B2`` Ada-shaped taxonomy: ``Constraint_Error``
* [done] ``B3`` ``Program_Error``
* [done] ``B4`` ``Storage_Error``
* [done] ``B5`` ``Tasking_Error``
* [done] ``B6`` Structured handlers with cleanup ordering (``ScopeGuard``)
* [done] ``B7`` Controlled types (``Initialize`` / ``Adjust`` / ``Finalize``)

C. Tasking and protected objects
--------------------------------

* [done] ``C1`` Process-level isolation (subprocess supervisor)
* [done] ``C2`` Restart budget + terminal policies
* [done] ``C3`` Restart rate window (OTP-style)
* [done] ``C4`` In-process supervised tasks
* [done] ``C5`` Protected objects (mutual exclusion + entries)
* [done] ``C6`` Abort / ATC (cooperative abort tokens)
* [done] ``C7`` Timed entry calls / selective accepts
* [done] ``C8`` Ravenscar-profile subset (``RavenscarSet``)
* [done] ``C9`` Hang timeout + force-kill / restart (``hang_timeout`` /
  ``kill_grace``; ``FaultKind::Hang``)

D. Recovery and FDIR patterns
-----------------------------

* [done] ``D1`` Kill-and-restart supervisor
* [done] ``D2`` Checkpoint / rollback
* [done] ``D3`` Binary integrity restore
* [done] ``D4`` Self-heal of on-disk image/config
* [done] ``D5`` Randell recovery blocks (primary + alternates + acceptance)
* [done] ``D6`` N-version execution
* [done] ``D7`` Periodic health monitors
* [done] ``D8`` Fault history / telemetry log
* [done] ``D9`` Mode management (nominal / degraded / safe)

E. Host and language surfaces
-----------------------------

* [done] ``E1`` Rust crate API
* [done] ``E2`` C ABI + header + smoke
* [done] ``E3`` C ABI extended surface (self-heal / self-check / mode)
* [done] ``E4`` KDL configuration
* [done] ``E5`` C example applications — ``examples/c_host``, ``examples/c_smoke``

F. Flight / assurance
---------------------

* [done] ``F1`` NASA-style rustfmt/clippy floor (host)
* [done] ``F2`` ``no_std`` ``lovelacer-core``
* [done] ``F3`` Static resource pools (``StaticPool`` / ``CoreStaticPool``)
* [done] ``F4`` AORTE / formal subset story — ``docs/aorte.rst``
* [done] ``F5`` CI matrix: ``ada_rig`` + ``stress_rig`` + clippy

G. Test rig itself
------------------

* [done] ``G1`` Ada rig inventory + status matrix test
* [done] ``G2`` Implemented-feature suites wired into ``ada_rig``
* [done] ``G3`` Ignored scaffolds for every ``todo`` id (enforced via ``COVERAGE_MAP``)
* [done] ``G4`` Coverage report tying checklist ids → test names (``g4_checklist_to_test_coverage_report``)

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
* `aorte.rst <aorte.rst>`_
* `ravenscar.rst <ravenscar.rst>`_
* `stress_testing.rst <stress_testing.rst>`_
