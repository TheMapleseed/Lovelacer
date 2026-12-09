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
2. Unix: length-prefixed fault messages over a pipe (``LOVELACER_IPC_FD``).
3. Child runs the registered unit and exits with a status code.
4. Parent maps exit / signal / IPC message to ``Fault``, then heals.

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
