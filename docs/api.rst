API summary
===========

Rust (``lovelacer``)
--------------------

**Engine**

* ``Engine::builder()`` → ``EngineBuilder``
* ``Engine::with_defaults()`` / ``Engine::from_config`` / ``Engine::from_kdl_path``
* ``Engine::enter_worker_if_needed()``
* ``Engine::run_unit(name) -> Result<RunOutcome>``

**Config**

* ``StrategyKind``: ``SubprocessSupervisor``, ``ContractsRecovery``,
  ``CheckpointRollback``, ``BinaryIntegrity``
* ``TerminalPolicy``: ``AbortProcess``, ``ReturnError``, ``Degrade``
* ``load_kdl`` / ``load_kdl_str``

**Units**

* ``register_unit(name, fn)``
* ``register_c_unit`` (unsafe)
* ``#[lovelacer::unit]`` / ``#[lovelacer::unit(name = "...")]``
* ``try_run_as_worker()``

C (``lovelacer-ffi`` / ``lovelacer.h``)
--------------------------------------

* ``lovelacer_config_default``
* ``lovelacer_register_unit``
* ``lovelacer_maybe_run_worker``
* ``lovelacer_engine_new`` / ``lovelacer_engine_from_kdl`` / ``lovelacer_engine_free``
* ``lovelacer_run_unit``

Status codes: ``LOVELACER_OK``, ``LOVELACER_ERR_*``, ``LOVELACER_DEGRADED``.

Full contracts live in rustdoc and `../include/lovelacer.h <../include/lovelacer.h>`_.
