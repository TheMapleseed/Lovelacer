Space-coding compliance
=======================

Normative reference
-------------------

Lovelacer aims for **direct compliance** with:

* https://github.com/TheMapleseed/How-to-properly-format-code-for-space

That guide is the NASA / JPL-aligned corpus for how safety-critical code must
be **formatted, named, documented, and structured** (Power of 10 shapes,
Flight Dynamics style intent, warnings-as-defects).

Development peer checkout (when the GitHub URL is unavailable or private):

* ``Documents/nasaC`` — especially ``nasaC/rust/``
  (``power_of_10.md``, ``style_formatting.md``, ``flight_lints.toml``,
  ``compliance_checklist.md``)

Honesty gate
------------

This release is a **host supervisor / FDIR tooling** library, not a
``no_std`` flight computer core. Claiming DO-178C or full flight-core
Power of 10 parity would be false.

=============================== ===========================================
Shape                           This release
=============================== ===========================================
Edition 2024                    Yes
``panic = "abort"``             Yes (workspace profiles)
rustfmt NASA baseline           Yes (``rustfmt.toml``)
Clippy deny unwrap/panic/todo   Yes (workspace lints)
Documented ``.rst`` indexes     Yes
Bounded heal loop               Yes (``restart_budget + 1``)
All four heal strategies        Yes (implemented + tested)
Subprocess crash tests          Yes (fixture binary)
C ABI smoke                     Yes (``examples/c_smoke`` + FFI unit tests)
Restart window / multi-unit     Yes
No heap on flight paths         **Partial** — ``lovelacer-core`` is ``no_std``
                                vocabulary; host supervisor still uses heap
Audited ``unsafe`` only in FFI  Yes (subprocess FD + C ABI)
``process::exit`` in workers    Waived with ``clippy::exit`` allow + docs
Self-heal + self-check          Yes (on-disk; see ``self_heal.rst``)
Stress / soak batteries         Yes (``stress_rig``; soak via ``--ignored``)
=============================== ===========================================

Enforced today
--------------

1. **Rule 1 (control flow):** ``panic = "abort"``; heal path is structured
   ``Result`` / ``match``; no ``catch_unwind``.
2. **Rule 2 (bounds):** heal attempts capped by named
   ``restart_budget.saturating_add(1)``.
3. **Rule 7 (exits):** library code denies ``unwrap`` / ``expect`` / ``panic!``
   via Clippy (tests may use them).
4. **Rule 10 (warnings):** ``cargo clippy … -D warnings``; ``cargo fmt --check``.
5. **Documentation:** public items documented; project docs in ``.rst``.
6. **Style:** ``rustfmt.toml`` max width 100, 4 spaces, edition 2024.

Host-layer waivers (recorded)
-----------------------------

* **Heap** (``String``, ``HashMap``, ``Vec`` for IPC buffers) — required for
  KDL config and named unit registries on host. Not permitted on a future
  flight-core feature without a static-pool redesign.
* **Worker ``process::exit``** — required so the supervisor can observe
  unit completion; isolated behind ``worker_process_exit`` with
  ``#[allow(clippy::exit)]``.
* **Terminal ``process::abort``** — only when ``TerminalPolicy::AbortProcess``
  is selected (default). Prefer ``ReturnError`` in library-embedded hosts.

Mechanical gates
----------------

.. code-block:: bash

   cargo fmt --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace

Optional: run the peer ``nasa_check.py`` Rust P10 engine from the space-coding
corpus against flight-bound modules once a ``no_std`` core exists.

See `compliance_checklist.rst <compliance_checklist.rst>`_.
