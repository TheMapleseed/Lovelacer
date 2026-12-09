API summary
===========

Rust (``lovelacer``)
--------------------

**Engine**

* ``Engine::builder()`` → ``EngineBuilder``
* ``Engine::with_defaults()`` / ``Engine::from_config`` / ``Engine::from_kdl_path``
* ``Engine::enter_worker_if_needed()``
* ``Engine::run_unit`` / ``Engine::run_units``
* ``Engine::self_heal(SelfHealConfig)`` / ``run_self_heal``
* Builder: ``self_heal_known_good`` / ``self_heal_artifact`` / ``self_heal_config`` /
  ``self_heal_reexec``

**Self-check**

* ``run_self_checks`` / ``reset_and_self_check`` / ``SelfCheckConfig``
* ``install_self_health_monitors`` / ``sweep_self_health`` /
  ``clear_self_health_monitors``

**Config**

* ``StrategyKind``: ``SubprocessSupervisor``, ``ContractsRecovery``,
  ``CheckpointRollback``, ``BinaryIntegrity``
* ``TerminalPolicy``: ``AbortProcess``, ``ReturnError``, ``Degrade``
* ``restart_window`` / ``worker_exe`` / ``hang_timeout`` / ``kill_grace`` /
  ``load_kdl`` / ``load_kdl_str`` (KDL: ``hang_timeout_ms``, ``kill_grace_ms``)

**Contracts / faults / FDIR**

* ``UnitContract`` / ``ClassContract`` / ``ContractCaseSet`` / ``OldValues``
* ``RangeI64`` / ``RangeU64`` / ``for_all`` / ``exists``
* ``Fault`` / ``FaultKind`` / ``fault_history`` / ``record_fault``
* ``run_recovery_block`` / ``run_n_version`` / ``SystemMode`` / ``request_mode``
* ``HealthMonitor`` / ``run_health_monitors``

**Tasking**

* ``ProtectedObject`` / ``timed_entry`` / ``run_supervised_task``
* ``AbortToken`` / ``run_until_abort_or_done``
* ``RavenscarSet`` / ``StaticPool`` / ``Controlled`` / ``ScopeGuard``

**Core re-exports (``lovelacer-core``)**

* ``CoreFaultKind`` / ``CoreSystemMode`` / ``CoreRangeI64`` / ``CoreStaticPool``

C (``lovelacer-ffi`` / ``lovelacer.h``)
--------------------------------------

* ``lovelacer_config_default``
* ``lovelacer_register_unit`` (userdata lifetime: caller-owned for all calls)
* ``lovelacer_maybe_run_worker``
* ``lovelacer_engine_new`` / ``lovelacer_engine_from_kdl`` / ``lovelacer_engine_free``
* ``lovelacer_run_unit``
* ``lovelacer_self_heal`` / ``lovelacer_self_heal_ex``
* ``lovelacer_self_check``
* ``lovelacer_current_mode`` / ``lovelacer_request_mode`` /
  ``lovelacer_reset_mode`` / ``lovelacer_image_was_restored``

Status codes: ``LOVELACER_OK``, ``LOVELACER_ERR_*``, ``LOVELACER_DEGRADED``.
Modes: ``LOVELACER_MODE_NOMINAL`` / ``DEGRADED`` / ``SAFE``.

Full contracts live in rustdoc and `../include/lovelacer.h <../include/lovelacer.h>`_.

Lovelacer does **not** ship Ada language bindings; hosts are Rust and C only.
