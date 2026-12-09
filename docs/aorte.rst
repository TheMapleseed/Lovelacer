AORTE / formal assurance story
==============================

Ada featureset **F4**: how Lovelacer approaches high-assurance development
without claiming a full SPARK proof of the host supervisor.

Intent
------

* **A**ssume — document environmental assumptions (OS process model, writable
  known-good paths, cooperative ATC).
* **G**uarantee — module-level contracts (pre/post/invariant, class-wide,
  constrained subtypes, quantified predicates).
* **O**bligations — callers must register units before run; freeze Ravenscar
  sets before ``run_all``; poll abort tokens under ATC.
* **R**esults — ``RunOutcome``, fault history, mode transitions.
* **T**ests — ``ada_rig`` + ``stress_rig`` are the executable assurance gate.
* **E**vidence — checklists in ``docs/`` and CI workflow artifacts.

What is formalized today
------------------------

* Bounded storage (fault history, health monitors, static pools, Ravenscar
  task slots) — Power of 10 style limits.
* Explicit fault taxonomy aligned with Ada predefined exceptions.
* Contract evaluation order: unit pre → class pre → body → unit post →
  class post → class invariant.
* ``lovelacer-core`` (``no_std``) carries freestanding discriminants for
  fault/mode/range/pool so flight software can share vocabulary without the
  host allocator.

What is *not* claimed
---------------------

* End-to-end SPARK proof of ``lovelacer`` or the C ABI.
* Hard real-time scheduling analysis.
* Non-cooperative preemptive abort of arbitrary Rust threads.

Path forward
------------

1. Keep expanding ``ada_rig`` coverage as APIs land.
2. Prefer ``lovelacer-core`` types at freestanding boundaries.
3. Optionally annotate new pure functions for external provers; keep host I/O
   and process control outside the proved subset.
