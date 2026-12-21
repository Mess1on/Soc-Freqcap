# R4 policy core

This crate has no C ABI, device I/O, sysfs/procfs access, or mutable global state. It is a Rust production component of the R4 daemon.

The historical C implementation and migration comparisons are preserved on the `legacy/c-reference` branch; they are not dependencies of the mainline crate or the release payload.
