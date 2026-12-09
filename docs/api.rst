API summary
===========

Rust (``lovelacer``)
--------------------

**Engine**

* ``Engine::builder()`` → ``EngineBuilder``
* ``Engine::with_defaults()`` / ``Engine::from_config`` / ``Engine::from_kdl_path``
* ``Engine::enter_worker_if_needed()``
* ``Engine::run_unit(name) -> Result<RunOutcome>``
* ``Engine::run_units(&[names]) -> Result<Vec<UnitRunResult>>``
* ``Engine::self_heal(SelfHealConfig)`` / ``run_self_heal`` / builder
  ``self_heal_known_good``

**Config**

* ``StrategyKind``: ``SubprocessSupervisor``, ``ContractsRecovery``,
  ``CheckpointRollback``, ``BinaryIntegrity``
* ``TerminalPolicy``: ``AbortProcess``, ``ReturnError``, ``Degrade``
* ``restart_window`` / ``worker_exe`` / ``load_kdl`` / ``load_kdl_str``

**Units / contracts / checkpoints / integrity**

* ``register_unit`` / ``register_c_unit`` / ``#[lovelacer::unit]``
* ``register_contract`` / ``UnitContract``
* ``register_checkpoint_hooks`` / ``take_checkpoint`` / ``restore_checkpoint``
* ``set_integrity_policy`` / ``verify_artifact`` / ``restore_from_known_good``
* ``try_run_as_worker()``

C (``lovelacer-ffi`` / ``lovelacer.h``)
--------------------------------------

* ``lovelacer_config_default``
* ``lovelacer_register_unit``
* ``lovelacer_maybe_run_worker``
* ``lovelacer_engine_new`` / ``lovelacer_engine_from_kdl`` / ``lovelacer_engine_free``
* ``lovelacer_run_unit``
* ``lovelacer_self_heal``

Status codes: ``LOVELACER_OK``, ``LOVELACER_ERR_*``, ``LOVELACER_DEGRADED``.

Full contracts live in rustdoc and `../include/lovelacer.h <../include/lovelacer.h>`_.
