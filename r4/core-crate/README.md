# R4 policy-core

Standalone pure-Rust business logic extracted from Soc-Freqcap R3.

This crate has no C ABI, device I/O, sysfs/procfs access, or mutable global state.
It is a first migration slice, not the production daemon. The original C oracle and
R3 daemon remain the release baseline until later phases pass differential and device gates.
