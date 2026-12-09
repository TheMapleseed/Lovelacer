Ada bindings for Lovelacer
==========================

Thin (``lovelacer.ads``) and thick (``lovelacer_thick.ads`` / ``.adb``) bindings
over the C ABI in ``include/lovelacer.h`` / ``liblovelacer``.

Build (GNAT)
------------

1. Build the C library::

     cargo build -p lovelacer-ffi --release

2. Compile the Ada side against the header and library, for example::

     gnatmake -I. examples/ada_host/main.adb \
       -largs -L../../target/release -llovelacer -ldl -lpthread -lm

See ``examples/ada_host/`` for a complete host sample.
