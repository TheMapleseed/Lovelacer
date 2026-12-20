Lovelacer
=========

.. image:: docs/architecture.png
   :alt: Lovelacer architecture: Rust and C hosts feed the policy engine and heal strategies
   :align: center
   :width: 980px

Ada-inspired **configurable self-healing** for **Rust** and **C** hosts
(Rust edition **2024**). Not an Ada language toolchain or Ada source binding.

**Repository:** https://github.com/TheMapleseed/Lovelacer

Unconfigured default matches Ada-style isolation: isolate each protected unit
in a **subprocess**, and on fault **kill the worker and restart** until the
restart budget is exhausted, then apply the terminal policy (default:
**abort process**).

Heal strategies (all implemented + tested): subprocess supervision, contracts
+ recovery, checkpoint/rollback, and binary integrity. Reliability extras cover
class contracts, ATC, Ravenscar subset, hang timeout, recovery blocks,
N-version, modes, and more — see the featureset checklist.

**Self-heal:** Lovelacer can verify/restore its own on-disk image (and optional
config) and run built-in self-checks — `docs/self_heal.rst <docs/self_heal.rst>`_.

Crash, hang, and “preemptive” abort
-----------------------------------

Lovelacer’s **real preemption boundary is the OS process**, not a Rust thread.

**Crashes / non-zero exits**
  Under ``subprocess_supervisor``, the parent spawns a worker, reaps it on
  exit/signal, classifies a ``Fault``, and **kills-and-restarts** within
  ``restart_budget`` (optional OTP-style ``restart_window``). This is the
  default running-system model for crashing workers.

**Hangs / wedged workers**
  Set ``hang_timeout`` / KDL ``hang_timeout_ms`` (``0`` = disabled). When the
  wall clock elapses, the supervisor sends **SIGTERM**, waits ``kill_grace`` /
  ``kill_grace_ms``, then **SIGKILL**, records ``FaultKind::Hang``, and heals
  with a fresh spawn. Soft-fault IPC is read **after** the child exits so a
  hung worker cannot block the parent on the pipe. See
  `docs/architecture.rst <docs/architecture.rst>`_.

**Cooperative ATC (in-process)**
  ``AbortToken`` / ``run_until_abort_or_done`` is **cooperative**: units must
  poll the token. A tight loop that never checks will not stop. This matches
  safe Rust in one address space; it is **not** Ada-style asynchronous abort of
  an arbitrary thread.

**How to get actual preemption**
  * Prefer **subprocess isolation** for anything that can hang or corrupt
    state; use hang timeout as the force-kill path (already implemented).
  * Treat in-process supervision as tests / short trusted units only.
  * Do **not** expect OS thread cancel (``pthread_cancel`` / abrupt thread
    kill) against arbitrary Rust — that is undefined behavior around locks,
    allocators, and TLS, and is out of scope.
  * For finer kill than “whole supervisor process”: put each unit (or ATC
    region) in its **own child process / job**, and abort by killing that
    child (same SIGTERM→SIGKILL path). Optional host OS tools (Linux cgroups,
    Windows Job Objects) can kill process trees; Lovelacer’s contract remains
    “killable boundary = process (or job), not thread.”
  * Async/`select` cancellation is a useful middle ground for structured
    concurrency, but it is still cooperative at the language level.

**Related honesty limits**
  * **Ravenscar** here is a **profile subset** (``RavenscarSet``), not a full
    Ravenscar runtime — `docs/ravenscar.rst <docs/ravenscar.rst>`_.
  * **AORTE** is an assurance **story** (assume/guarantee/tests/evidence), not
    an end-to-end SPARK proof — `docs/aorte.rst <docs/aorte.rst>`_.
  * **Self-heal** repairs **on-disk** image/config using intact in-memory code;
    in-RAM corruption still needs an **outer** supervisor (another Lovelacer
    process or OS watchdog) — `docs/self_heal.rst <docs/self_heal.rst>`_.
  * Host ``lovelacer`` may allocate; freestanding vocabulary lives in
    ``lovelacer-core`` (``no_std``) — `docs/compliance.rst <docs/compliance.rst>`_.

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
   cargo test -p lovelacer --test stress_rig -- --ignored   # soak
   bash examples/c_smoke/run.sh
   bash examples/c_host/run.sh

Profiles use ``panic = "abort"`` (Power of 10 Rule 1).

Testing (real integration — not mocks)
--------------------------------------

Default ``cargo test --workspace`` runs the full battery (100+ tests). Cases
spawn **real OS processes**, corrupt **real on-disk images**, and assert
observable exit codes / markers. There is no fake supervisor stub for the
default heal path.

**Subprocess supervision** (``tests/subprocess_crash.rs``,
``tests/stress_mods/subprocess.rs``)
  Uses ``lovelacer_subprocess_fixture`` as ``worker_exe``. Soft faults, abort,
  hang+force-kill, and restart storms are exercised against live children with
  Unix ``AUTH_FD`` / Windows named-pipe auth.

**Self-heal + re-exec** (``tests/self_heal.rs``)
  * ``self_heal_reexec_loads_restored_image`` —
    ``lovelacer_self_heal_reexec_fixture`` corrupts its own image, restores
    from known-good, re-execs, prints ``reexec-ok``.
  * ``self_heal_reexec_then_supervise_subprocesses`` — same restore+re-exec,
    then the healed process keeps supervising flaky workers to
    ``Success { restarts: 2 }`` and prints ``reexec-supervise-ok``. This is
    the real-world outer path: heal yourself, then keep restarting others.

**Ada featureset rig** (``tests/ada_rig.rs``)
  Maps checklist rows to active tests (contracts, FDIR, tasking, host/C
  surface). See `docs/ada_featureset_checklist.rst
  <docs/ada_featureset_checklist.rst>`_.

**Stress / soak** (``tests/stress_rig.rs``)
  Default battery runs in CI. Longer soak cases are ``#[ignore]`` by design
  (restart storm, PO contention, entry chatter, subprocess soft-fault soak);
  force with ``--ignored``. Details:
  `docs/stress_testing.rst <docs/stress_testing.rst>`_.

**C ABI smoke**
  ``tests/c_smoke.rs`` + ``examples/c_smoke`` / ``examples/c_host`` link the
  real ``lovelacer-ffi`` library and run units through the C header.

Honesty notes live under *Crash, hang, and “preemptive” abort* above and in
`docs/self_heal.rst <docs/self_heal.rst>`_ / `docs/architecture.rst
<docs/architecture.rst>`_.

License
-------

GNU General Public License v3.0 or later — see ``LICENSE``.

.. image:: Lovelacer.jpeg
   :alt: Engraving of Ada Lovelace with Analytical Engine diagrams
   :align: center
   :width: 640px
