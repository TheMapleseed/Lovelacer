Ravenscar subset in Lovelacer
=============================

Ada featureset **C8**. The ``RavenscarSet`` API enforces:

* Fixed task slots (``MAX_RAVENSCAR_TASKS``)
* Register-only before ``freeze()``
* ``allow_abort = false`` (no ATC under the profile)
* ``run_all`` only after freeze, via supervised static bodies

This is a **profile subset**, not a full Ravenscar runtime.
