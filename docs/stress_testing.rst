Stress and soak testing
=======================

The Ada featureset checklist (`ada_featureset_checklist.rst`) tracks *what*
exists. The stress rig batters *how* those pieces hold under load.

Location
--------

* ``crates/lovelacer/tests/stress_rig.rs`` — entry
* ``crates/lovelacer/tests/stress_mods/`` — heal / FDIR / concurrency / soak

Default battery (CI)
--------------------

Runs in a few seconds; exercises restart storms, budget/window edges, contract
recovery loops, fault-history ring wrap, recovery blocks, N-version policies,
health-monitor capacity, self-heal + integrity churn, protected-object
contention, timed entry, supervised tasks, mode transitions, and related
helpers::

   cargo test -p lovelacer --test stress_rig

Soak (opt-in)
-------------

Longer campaigns are ``#[ignore]``. Force them when you want a heavier
workout::

   cargo test -p lovelacer --test stress_rig -- --ignored --nocapture

Soak cases today:

* ``soak_restart_storm`` — 50 000 in-process heal cycles
* ``soak_protected_object_contention`` — 32 workers × 10 000 increments
* ``soak_entry_barrier_chatter`` — 2 000 entry/producer rounds
* ``soak_subprocess_soft_fault`` — 128 real subprocess recoveries

Default battery also includes subprocess soft-fault / abort / success storms
against ``lovelacer_subprocess_fixture``.

End-to-end self-heal → supervise (not in soak)
----------------------------------------------

The real-world path “restore + re-exec the supervisor, then keep restarting
worker subprocesses” lives under ``tests/self_heal.rs``
(``self_heal_reexec_then_supervise_subprocesses``) and is part of the default
``cargo test -p lovelacer --test self_heal`` / workspace gate — see
`self_heal.rst <self_heal.rst>`_ and the root ``README.rst`` testing section.

Full gate
---------

Recommended local / CI sequence::

   cargo test -p lovelacer
   cargo test -p lovelacer --test ada_rig
   cargo test -p lovelacer --test self_heal
   cargo test -p lovelacer --test stress_rig
   cargo test -p lovelacer --test stress_rig -- --ignored
   cargo clippy -p lovelacer --all-targets -- -D warnings

Related
-------

* `ada_featureset_checklist.rst <ada_featureset_checklist.rst>`_
* `.github/workflows/ada_rig.yml` — CI runs ``ada_rig`` + ``stress_rig``
