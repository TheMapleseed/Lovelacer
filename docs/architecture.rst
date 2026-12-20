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
4. Parent writes an auth record (``LVA1`` + supervisor pid + random token)
   on a pipe channel (Unix ``LOVELACER_AUTH_FD`` inherited FD; Windows
   ``LOVELACER_AUTH_HANDLE`` named pipe path — not an inheritable HANDLE),
   closes the write end after the worker connects, and the worker verifies
   parent-pid binding with a bounded timed read. Soft-fault messages use
   ``LOVELACER_IPC_FD`` (Unix) and are read **after** the child exits.
   Workers are spawned in their own process group for hang SIGTERM/SIGKILL.
   Unix descendants that leave that group are still reaped from the recorded
   pid/start-tick set. The worker reports each `fork` child on a notify pipe
   before that child runs, and the per-spawn environment token remains a
   second identity check if a descendant clears that token.
   On Windows, worker ``CreateProcess`` uses an explicit HANDLE_LIST so only
   stderr is inherited from the supervisor, and the worker is assigned to a
   kill-on-close job while still suspended so hang-kill and wait reap
   descendants with the worker.
5. Parent maps exit / signal / hang / IPC message to ``Fault``, then heals.

Integrity digests are **SHA-256** (buffers/files larger than 64 MiB error;
no silent truncation). Restore stages via an exclusive non-symlink temp file,
opens known-good without following final-component symlinks (Unix:
``O_NOFOLLOW`` + ``fstat``), keeps a backup for rollback on post-publish
mismatch, and re-verifies digests against the sealed expectation (no
reseal-to-attacker). Path roots must be absolute and confining (not ``/`` or a drive root).
Env-driven / simple-C self-heal and KDL ``self_heal`` / ``worker_exe``
(without roots) default to the current executable's parent directory.
Unrestricted mode and ``in_process #true`` are out-of-band only
(``LOVELACER_ALLOW_UNRESTRICTED_PATHS``, Rust builder / C API) — not
selectable from KDL. Env unrestricted mode requires an explicit
``LOVELACER_SELF_HEAL_REEXEC`` to re-exec after restore. Hang-kill: Linux
holds a ``pidfd`` from spawn; macOS/FreeBSD/Linux verify parent-pid (other
Unix uses ``waitid`` ``WNOWAIT``) before process-group SIGTERM→SIGKILL.
Worker auth uses an inherited pipe (Unix FD / Windows HANDLE); the parent
closes its auth read end after spawn; Unix workers scrub surplus FDs in
``pre_exec``. Integrity opens refuse final-component symlinks/reparse points
on Unix and Windows (fail closed elsewhere). Post-restore re-exec uses a
host-local signature refresh only where the OS requires it (``codesign``
gets a ``--`` operand separator on macOS).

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
