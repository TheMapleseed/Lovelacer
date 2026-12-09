Compliance checklist
====================

Audit Lovelacer changes against the space-coding standard
(`How-to-properly-format-code-for-space`_ / ``nasaC/rust``).
Mark items only with evidence (CI log, review note).

.. _How-to-properly-format-code-for-space:
   https://github.com/TheMapleseed/How-to-properly-format-code-for-space

A. Process
----------

* [ ] Edition **2024** on all crates
* [ ] ``Cargo.lock`` reviewed for release pins
* [ ] Changes reviewed against ``docs/compliance.rst``

B. Formatting and writing
-------------------------

* [ ] ``cargo fmt --check`` passes under ``rustfmt.toml``
* [ ] Clippy workspace denies pass (``-D warnings``)
* [ ] Public items have rustdoc (purpose / errors / panic contract)
* [ ] No glob imports in library modules
* [ ] Identifiers are descriptive (NASA meaning, not shorthand dumps)

C. Power of 10 shapes (host layer)
---------------------------------

* [ ] **R1** No recursion / unwind control flow; ``panic = "abort"``
* [ ] **R2** Heal / poll loops use named bounds
* [ ] **R3** Heap use limited to documented host paths (or waived in
  ``compliance.rst``)
* [ ] **R4** New public APIs prefer ≤2 parameters (param structs)
* [ ] **R5** No raw multi-indirection in core; FFI pointers audited
* [ ] **R6** Every ``unsafe`` block has a ``SAFETY:`` rationale
* [ ] **R7** No ``unwrap`` / ``expect`` / ``panic!`` in non-test library code
* [ ] **R10** Warnings treated as defects in CI

D. FFI
------

* [ ] C header matches exported symbols
* [ ] Register-before-worker startup order documented
* [ ] Userdata lifetime contract stated for C units

E. Honesty
----------

* [ ] No claim of DO-178C / full flight-core P10 without a ``no_std`` core
* [ ] Host waivers listed in ``compliance.rst`` remain accurate
