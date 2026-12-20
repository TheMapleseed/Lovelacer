Self-heal (healer heals itself)
===============================

Lovelacer must protect **its own** on-disk image and optional config, not only
host units.

Bootstrap model
---------------

1. Host provides a **known-good** sibling image (``LOVELACER_KNOWN_GOOD`` or
   KDL ``self_heal { known_good "..." }``).
2. On engine construction (or ``Engine::self_heal`` / ``run_self_heal``),
   Lovelacer runs its **own** ``binary_integrity`` strategy against internal
   units. When ``expected_digest`` is unset and the artifact is the current
   executable, the known-good file must match the running image digest;
   a replaced known-good cannot authorize restore+re-exec of a different
   binary. On Linux and Android the running-image digest is taken from
   ``/proc/self/exe``, which stays tied to the mapped inode after the
   launch path is replaced. Other hosts pin the launch-path descriptor on
   first cache and re-read that handle from the start. Unpinned re-exec is
   refused when ``artifact`` is not the current executable:

   * ``lovelacer.self_image`` — process / library image on disk
   * ``lovelacer.self_config`` — optional config file (restore from
     ``*.known_good`` sibling when present)

3. If the image was restored, optional **re-exec** loads the healed bytes
   (``reexec_after_restore`` / ``LOVELACER_SELF_HEAL_REEXEC``). Coverage
   (real processes, not mocks):

   * ``lovelacer_self_heal_reexec_fixture`` +
     ``self_heal_reexec_loads_restored_image`` — corrupt on-disk image →
     restore → ``exec`` → second entry prints ``reexec-ok``.
   * ``lovelacer_reexec_supervise_fixture`` +
     ``self_heal_reexec_then_supervise_subprocesses`` — same restore+re-exec,
     then the healed supervisor keeps spawning this binary as workers,
     restarts a flaky unit twice, and prints ``reexec-supervise-ok``.

   On macOS, re-exec refreshes an ad-hoc code signature
   (``codesign --force -s -``) so Gatekeeper/AMFI will load the restored
   image. After both files still match the sealed digest, the signed
   snapshot is published to the artifact and known-good together so the
   next bootstrap does not restore and re-exec in a loop. Callers that pin
   ``expected_digest`` should reseal from the updated known-good after that
   local resign.    If restore succeeds and a later config heal, resign prepare, or re-exec
   fails, the next ``run_self_heal`` retries re-exec even when the on-disk
   pair already matches, so a healed disk image is not left running under
   the old in-memory process. After a macOS resign changes the digest, that
   retry accepts the published known-good digest for the pending re-exec
   instead of a caller pin from before the resign. Restores use temp+rename to avoid ``ETXTBSY`` on mapped
   executables.

Self-checks
-----------

Before and after healing, hosts should call ``run_self_checks`` /
``reset_and_self_check``:

* ``self_image`` digest vs known-good
* optional ``self_config`` digest
* system mode (optionally require Nominal)
* fault-history capacity bound

``install_self_health_monitors`` registers periodic probes
(``lovelacer.self_check.image`` / ``.mode``) for ``sweep_self_health``.

Limits (honesty)
----------------

Integrity uses **SHA-256** digests. A restore copies known-good only after the
source still matches the sealed digest (and re-checks the published artifact).

Self-heal verifies and repairs **on-disk** artifacts using code that is still
intact **in memory**. If the running image is already corrupted in RAM, only an
**outer** supervisor can recover:

* another Lovelacer process using ``subprocess_supervisor``, or
* an OS / watchdog supervisor

Recommended host pattern: outer supervisor → inner process with self-heal
enabled at startup.

Rust
----

.. code-block:: rust

   use lovelacer::{
       Engine, SelfCheckConfig, SelfHealConfig, TerminalPolicy, run_self_checks,
       run_self_heal,
   };

   fn main() -> lovelacer::Result<()> {
       Engine::enter_worker_if_needed();

       let engine = Engine::builder()
           .self_heal_known_good("/opt/app/lovelacer.known_good")
           .self_heal_artifact("/opt/app/lovelacer") // optional override
           .self_heal_reexec(true)
           .terminal(TerminalPolicy::ReturnError)
           .build()?;

       let checks = run_self_checks(SelfCheckConfig {
           known_good_path: "/opt/app/lovelacer.known_good".into(),
           artifact_path: Some("/opt/app/lovelacer".into()),
           expected_digest: None,
           config_path: None,
           expected_config_digest: None,
           require_nominal_mode: true,
       })?;
       assert!(checks.all_ok);

       let _ = engine;
       let _ = run_self_heal;
       Ok(())
   }

KDL
---

.. code-block:: kdl

   lovelacer {
       self_heal {
           known_good "/opt/app/lovelacer.known_good"
           artifact "/opt/app/lovelacer"
           config "/opt/app/lovelacer.kdl"
           reexec_after_restore #true
       }
   }

Tests
-----

* ``cargo test -p lovelacer --test self_heal`` — functional self-heal + checks
* ``cargo test -p lovelacer --test stress_rig self_heal_stress`` — corruption storms

Environment
-----------

* ``LOVELACER_KNOWN_GOOD`` — known-good image path for ``SelfHealConfig::from_env``
* ``LOVELACER_SELF_HEAL_REEXEC`` — ``1``/``true`` to re-exec after restore
  (default when using ``from_env``: enabled)
* ``LOVELACER_ALLOWED_PATH_ROOT`` — absolute confining roots (``:`` / ``;``
  separated); ``/`` and drive roots are rejected
* ``LOVELACER_ALLOW_UNRESTRICTED_PATHS`` — trusted-host opt-in for empty roots
  (same trust class as ``LOVELACER_KNOWN_GOOD``). Re-exec after restore
  defaults on only for confined env mode when the known-good is a sibling of
  the current executable; otherwise set ``LOVELACER_SELF_HEAL_REEXEC``
  explicitly.
