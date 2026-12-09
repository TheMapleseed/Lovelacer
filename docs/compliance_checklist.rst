Compliance checklist
====================

Audit Lovelacer changes against the space-coding standard
(`How-to-properly-format-code-for-space`_ / ``nasaC/rust``).
Mark items only with evidence (CI log, review note).

.. _How-to-properly-format-code-for-space:
   https://github.com/TheMapleseed/How-to-properly-format-code-for-space

A. Process
----------

* [x] Edition **2024** on all crates — ``Cargo.toml`` workspace ``edition = "2024"``
* [x] ``Cargo.lock`` reviewed for release pins — workspace deps checksummed
  (``kdl`` 6.5.0, ``inventory`` 0.3.25, ``libc`` 0.2.x, ``thiserror``,
  ``tempfile``); no unpinned git/path deps outside the workspace
* [x] Changes reviewed against ``docs/compliance.rst`` — table updated for core/self-heal

B. Formatting and writing
-------------------------

* [x] ``cargo fmt --check`` passes under ``rustfmt.toml`` — CI ``Format`` step
* [x] Clippy workspace denies pass (``-D warnings``) — CI ``Clippy`` step
* [x] Public items have rustdoc (purpose / errors / panic contract) — ``missing_docs = deny``
* [x] No glob imports in library modules — ``wildcard_imports = deny``
* [x] Identifiers are descriptive (NASA meaning, not shorthand dumps)

C. Power of 10 shapes (host layer)
---------------------------------

* [x] **R1** No recursion / unwind control flow; ``panic = "abort"``
* [x] **R2** Heal / poll loops use named bounds
* [x] **R3** Heap use limited to documented host paths (or waived in
  ``compliance.rst``) — host waived; ``lovelacer-core`` is ``no_std``
* [x] **R4** New public APIs prefer ≤2 parameters (param structs)
* [x] **R5** No raw multi-indirection in core; FFI pointers audited
* [x] **R6** Every ``unsafe`` block has a ``SAFETY:`` rationale
* [x] **R7** No ``unwrap`` / ``expect`` / ``panic!`` in non-test library code
* [x] **R10** Warnings treated as defects in CI

D. FFI
------

* [x] C header matches exported symbols — ``include/lovelacer.h`` + ``lovelacer-ffi``
* [x] Register-before-worker startup order documented — header + getting_started
* [x] Userdata lifetime contract stated for C units — header comment

E. Honesty
----------

* [x] No claim of DO-178C / full flight-core P10 without a ``no_std`` core —
  ``lovelacer-core`` exists; host still heapful (documented)
* [x] Host waivers listed in ``compliance.rst`` remain accurate
