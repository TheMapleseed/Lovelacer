Architecture
============

Policy engine
-------------

``Engine`` loads an ``EngineConfig``, resolves a ``HealStrategy`` from the
registry, and runs a named unit inside a **bounded** heal loop:

* Maximum attempts = ``restart_budget + 1`` (named upper bound; Power of 10 Rule 2)
* On success: return ``RunOutcome::Success``
* On fault with remaining budget: ``heal`` then retry
* On exhaustion: apply ``TerminalPolicy``

Strategies
----------

======================== ==============================================
Kind                     Status
======================== ==============================================
``subprocess_supervisor`` Default; kill worker + restart (IPC on Unix)
``contracts_recovery``   Pre/post/invariant + recovery handlers
``checkpoint_rollback``  Snapshot before run; restore on fault
``binary_integrity``     Digest verify; restore from known-good image
======================== ==============================================

Also supported on the engine:

* ``run_units`` — sequential multi-unit supervision
* ``restart_window`` / ``restart_window_max`` — OTP-style rate limiting
* ``worker_exe`` — override worker binary for subprocess tests/hosts

Subprocess supervisor
---------------------

1. Parent spawns ``current_exe`` with ``LOVELACER_WORKER=<unit>``.
2. Parent waits for the child (optional ``hang_timeout`` / ``hang_timeout_ms``).
3. On hang: SIGTERM, wait ``kill_grace`` / ``kill_grace_ms``, then SIGKILL;
   fault kind ``Hang``; heal/restart within budget.
4. Unix: parent writes an auth record (``LVA1`` + random token) on
   ``LOVELACER_AUTH_FD``; the worker refuses to run without it. Soft-fault
   messages use ``LOVELACER_IPC_FD`` and are read **after** the child exits
   (so a wedged worker cannot block the supervisor on IPC). Workers are
   spawned in their own process group for hang SIGTERM/SIGKILL.
5. Parent maps exit / signal / hang / IPC message to ``Fault``, then heals.

Integrity digests are **SHA-256**. Restore stages via an exclusive
non-symlink temp file, keeps a backup for rollback on post-publish mismatch,
and re-verifies digests against the sealed expectation (no reseal-to-attacker).
Paths for known-good / artifact / ``worker_exe`` reject symlinks and may be
constrained with KDL ``allowed_path_root`` (repeatable; empty = unrestricted
trusted-host selection).

``hang_timeout`` of zero (default) waits until the child exits — crash restart
only. Set a positive timeout for hang detection on running systems.

Units must be registered in **both** supervisor and worker entry (workers
re-enter process startup). Prefer ``register_unit`` /
``lovelacer_register_unit`` before ``enter_worker_if_needed`` /
``lovelacer_maybe_run_worker``.

Layering (compliance)
---------------------

================== =====================================================
Layer              Constraint
================== =====================================================
Host supervisor    ``std`` + alloc OK (this release); lint floor enforced
C FFI              Audited ``unsafe`` only; documented SAFETY comments
Future flight-core ``no_std`` / no-alloc target — see compliance.rst
================== =====================================================

Crate layout mirrors the space-coding expectation of separated FFI and core
concerns (``lovelacer`` vs ``lovelacer-ffi``).
