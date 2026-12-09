Getting started
===============

Prerequisites
-------------

* Rust **1.85+** (edition 2024), with ``rustfmt`` and ``clippy``
* Optional: a C toolchain to link ``liblovelacer`` from
  ``crates/lovelacer-ffi``

Rust host
---------

1. Add the crate dependency (path or eventual crates.io).
2. Register units **before** the worker gate.
3. Build an ``Engine`` (defaults or KDL).
4. Run named units.

.. code-block:: rust

   use lovelacer::{Engine, TerminalPolicy, register_unit};

   fn healthy() -> Result<(), String> {
       Ok(())
   }

   fn main() -> lovelacer::Result<()> {
       register_unit("healthy", healthy);
       Engine::enter_worker_if_needed();

       let engine = Engine::builder()
           .restart_budget(3)
           .terminal(TerminalPolicy::ReturnError)
           .build()?;

       let outcome = engine.run_unit("healthy")?;
       let _ = outcome;
       Ok(())
   }

Or use the attribute macro:

.. code-block:: rust

   #[lovelacer::unit]
   fn healthy() -> Result<(), String> {
       Ok(())
   }

C host
------

Startup order is mandatory (re-exec workers re-enter ``main``):

1. ``lovelacer_register_unit(...)`` for every unit
2. ``lovelacer_maybe_run_worker()`` — exits if this process is a child
3. ``lovelacer_engine_new`` / ``lovelacer_engine_from_kdl``
4. ``lovelacer_run_unit``
5. ``lovelacer_engine_free``

Header: `../include/lovelacer.h <../include/lovelacer.h>`_

Run the fuller C host sample::

   bash examples/c_host/run.sh

Self-heal bootstrap
-------------------

.. code-block:: rust

   let engine = Engine::builder()
       .self_heal_known_good("/opt/app/lovelacer.known_good")
       .self_heal_reexec(true)
       .terminal(TerminalPolicy::ReturnError)
       .build()?;

See `self_heal.rst <self_heal.rst>`_.

Configuration
-------------

Without a config file, defaults are:

* strategy: ``subprocess_supervisor``
* ``restart_budget``: ``3``
* terminal: ``abort_process``
* ``backoff_ms``: ``50``

KDL example: `../examples/lovelacer.kdl <../examples/lovelacer.kdl>`_

Booleans in KDL 2.0 use ``#true`` / ``#false``.
