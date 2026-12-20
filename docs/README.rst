Lovelacer documentation
=======================

All human-facing project docs are **``.rst``** (reStructuredText), matching the
space-coding documentation practice in
`How-to-properly-format-code-for-space
<https://github.com/TheMapleseed/How-to-properly-format-code-for-space>`_.

Document map
------------

* `getting_started.rst <getting_started.rst>`_ — install, register units, run
* `architecture.rst <architecture.rst>`_ — engine, strategies, IPC, C FFI
* `architecture.png <architecture.png>`_ — architecture diagram (also at the top of the project README)
* `compliance.rst <compliance.rst>`_ — NASA/JPL Power of 10 alignment
* `compliance_checklist.rst <compliance_checklist.rst>`_ — release audit list
* `self_heal.rst <self_heal.rst>`_ — healer heals itself (bootstrap model)
* `ada_featureset_checklist.rst <ada_featureset_checklist.rst>`_ — reliability
  featureset checklist (Ada-inspired; Rust/C implementation) + test-rig notes
* `stress_testing.rst <stress_testing.rst>`_ — stress / soak battering rig
* `aorte.rst <aorte.rst>`_ — AORTE / formal assurance story
* `ravenscar.rst <ravenscar.rst>`_ — Ravenscar-profile subset notes
* `../LICENSE <../LICENSE>`_ — GNU GPLv3 (or later)
* `api.rst <api.rst>`_ — Rust and C API reference (summary)

Parent index: `../README.rst <../README.rst>`_

Tooling artifacts (not prose, but compliance gates)
---------------------------------------------------

* ``../rustfmt.toml`` — stable NASA-aligned rustfmt baseline
* ``../clippy.toml`` — cognitive / argument thresholds
* ``../rust-toolchain.toml`` — stable + rustfmt + clippy
* ``../Cargo.toml`` ``[workspace.lints]`` — deny unwrap/panic/todo/…
