Lovelacer
=========

Ada-inspired **configurable self-healing** for **Rust** and **C** hosts
(Rust edition **2024**). Not an Ada language toolchain or Ada source binding.

**Repository:** https://github.com/TheMapleseed/Lovelacer

Unconfigured default matches Ada-style isolation: isolate each protected unit
in a **subprocess**, and on fault **kill the worker and restart** until the
restart budget is exhausted, then apply the terminal policy (default:
**abort process**).

Heal strategies (all implemented + tested): subprocess supervision, contracts
+ recovery, checkpoint/rollback, and binary integrity. Reliability extras cover
class contracts, ATC, Ravenscar subset, recovery blocks, N-version, modes, and
more — see the featureset checklist.

**Self-heal:** Lovelacer can verify/restore its own on-disk image (and optional
config) and run built-in self-checks — `docs/self_heal.rst <docs/self_heal.rst>`_.

Documentation index
-------------------

* `docs/README.rst <docs/README.rst>`_ — documentation map
* `docs/getting_started.rst <docs/getting_started.rst>`_ — Rust / C quick start
* `docs/architecture.rst <docs/architecture.rst>`_ — policy engine and strategies
* `docs/api.rst <docs/api.rst>`_ — Rust and C API surface
* `docs/ada_featureset_checklist.rst <docs/ada_featureset_checklist.rst>`_ — featureset
* `docs/self_heal.rst <docs/self_heal.rst>`_ — healer heals itself
* `docs/stress_testing.rst <docs/stress_testing.rst>`_ — stress / soak rig
* `docs/aorte.rst <docs/aorte.rst>`_ — assurance story
* `docs/compliance.rst <docs/compliance.rst>`_ — NASA / JPL space-coding compliance
* `include/lovelacer.h <include/lovelacer.h>`_ — C ABI header

Workspace
---------

==================== ==================================================
Crate                Role
==================== ==================================================
``lovelacer``        Policy engine, strategies, KDL, self-heal (Rust)
``lovelacer-core``   ``no_std`` fault/mode/range/pool vocabulary
``lovelacer-macros`` ``#[lovelacer::unit]`` registration
``lovelacer-ffi``    C ABI (``cdylib`` / ``staticlib`` → ``liblovelacer``)
==================== ==================================================

Examples: ``examples/c_smoke``, ``examples/c_host``.

Build and gate
--------------

.. code-block:: bash

   cargo fmt --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   cargo test -p lovelacer --test ada_rig
   cargo test -p lovelacer --test self_heal
   cargo test -p lovelacer --test stress_rig
   bash examples/c_smoke/run.sh
   bash examples/c_host/run.sh

Profiles use ``panic = "abort"`` (Power of 10 Rule 1).

License
-------

MIT OR Apache-2.0 — see ``LICENSE-MIT`` and ``LICENSE-APACHE``.
