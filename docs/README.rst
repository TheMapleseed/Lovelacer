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
* `compliance.rst <compliance.rst>`_ — NASA/JPL Power of 10 alignment
* `compliance_checklist.rst <compliance_checklist.rst>`_ — release audit list
* `api.rst <api.rst>`_ — Rust and C API reference (summary)

Parent index: `../README.rst <../README.rst>`_

Tooling artifacts (not prose, but compliance gates)
---------------------------------------------------

* ``../rustfmt.toml`` — stable NASA-aligned rustfmt baseline
* ``../clippy.toml`` — cognitive / argument thresholds
* ``../rust-toolchain.toml`` — stable + rustfmt + clippy
* ``../Cargo.toml`` ``[workspace.lints]`` — deny unwrap/panic/todo/…
