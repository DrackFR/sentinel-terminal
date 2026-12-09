"""SQuant worker runtime: sandbox bootstrap, control channel, Arrow shared memory, jobs.

Everything in this package runs inside a sandboxed worker process supervised by the Rust
host (``sentinel-squant``). User code reaches it through :mod:`squant` and
:func:`squant._runtime.job.context`.
"""
