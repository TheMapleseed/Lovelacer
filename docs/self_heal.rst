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
   units:

   * ``lovelacer.self_image`` — process / library image on disk
   * ``lovelacer.self_config`` — optional config file (restore from
     ``*.known_good`` sibling when present)

3. If the image was restored, optional **re-exec** loads the healed bytes
   (``reexec_after_restore`` / ``LOVELACER_SELF_HEAL_REEXEC``).

Limits (honesty)
----------------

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

   use lovelacer::{Engine, SelfHealConfig, TerminalPolicy};

   fn main() -> lovelacer::Result<()> {
       Engine::enter_worker_if_needed();

       let engine = Engine::builder()
           .self_heal_known_good("/opt/app/lovelacer.known_good")
           .self_heal_reexec(true)
           .terminal(TerminalPolicy::ReturnError)
           .build()?;

       // Or explicit:
       // engine.self_heal(SelfHealConfig::from_env()?)?;

       let _ = engine;
       Ok(())
   }

KDL
---

.. code-block:: kdl

   lovelacer {
       self_heal {
           known_good "/opt/app/lovelacer.known_good"
           reexec_after_restore #true
       }
   }

Environment
-----------

* ``LOVELACER_KNOWN_GOOD`` — known-good image path for ``SelfHealConfig::from_env``
* ``LOVELACER_SELF_HEAL_REEXEC`` — ``1``/``true`` to re-exec after restore
  (default when using ``from_env``: enabled)
