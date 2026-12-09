Lovelacer
=========

Ada-inspired **configurable self-healing** for Rust crates and C hosts
(Rust edition **2024**).

**Repository:** https://github.com/TheMapleseed/Lovelacer

Unconfigured default matches Ada-style isolation: isolate each protected unit
in a **subprocess**, and on fault **kill the worker and restart** until the
restart budget is exhausted, then apply the terminal policy (default:
**abort process**).

All four heal strategies are implemented and covered by automated tests:
subprocess supervision, contracts + recovery, checkpoint/rollback, and binary
integrity. C hosts have a smoke harness under ``examples/c_smoke/``.

**Self-heal:** Lovelacer can verify/restore its own on-disk image (and optional
config) via ``Engine::self_heal`` / ``self_heal`` KDL — see
`docs/self_heal.rst <docs/self_heal.rst>`_.

Documentation index
-------------------

All project documentation is **reStructuredText** (``.rst``), indexed here for
GitHub rendering and reviewability.

* `docs/README.rst <docs/README.rst>`_ — documentation map
* `docs/getting_started.rst <docs/getting_started.rst>`_ — Rust and C quick start
* `docs/architecture.rst <docs/architecture.rst>`_ — policy engine and strategies
* `docs/compliance.rst <docs/compliance.rst>`_ — NASA / JPL space-coding compliance
* `docs/compliance_checklist.rst <docs/compliance_checklist.rst>`_ — audit checklist
* `docs/ada_featureset_checklist.rst <docs/ada_featureset_checklist.rst>`_ — Ada-style
  featureset checklist (done / partial / todo) + test rig
* `docs/api.rst <docs/api.rst>`_ — Rust and C API surface
* `examples/lovelacer.kdl <examples/lovelacer.kdl>`_ — sample KDL configuration
* `include/lovelacer.h <include/lovelacer.h>`_ — C ABI header

Space-coding compliance
-----------------------

Lovelacer follows the formatting, documentation, and Power of 10 *intent*
standard published as:

* https://github.com/TheMapleseed/How-to-properly-format-code-for-space

That corpus is the NASA / JPL-aligned peer standard (Power of 10, Flight
Dynamics style, analyzability). Local peer checkout used during development:
``Documents/nasaC`` (``nasaC/rust/``).

See `docs/compliance.rst <docs/compliance.rst>`_ for what is enforced today,
what is host-layer by design, and what remains for a future flight-core crate.

Workspace
---------

==================== ===============================================
Crate                Role
==================== ===============================================
``lovelacer``        Policy engine, strategies, KDL config (Rust)
``lovelacer-macros`` ``#[lovelacer::unit]`` registration
``lovelacer-ffi``    C ABI (``cdylib`` / ``staticlib`` → ``liblovelacer``)
==================== ===============================================

Build and gate
--------------

.. code-block:: bash

   cargo fmt --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace

Profiles use ``panic = "abort"`` (Power of 10 Rule 1: no unwind as control flow).

License
-------

MIT OR Apache-2.0
