# R4 Whole-App Gate

The R4 finish line is not “some Rust functions pass”. It is a standalone Rust production daemon.

## Required gates

1. `rust-anything obligations <repo> --check` returns no open obligations.
2. A Rust front door exists before removing the C runtime entry.
3. `app lift` produces the production ARM64 daemon without project-owned C.
4. No `sf_*` production C adapter remains in the link map.
5. CPU/GPU down-only, CPU Min system ownership, WALT disabled, event fallback, handback and recovery all retain their R3 contracts.
6. C oracle comparisons, golden cases, ARM64 checks, isolated QEMU, and real-device A/B checks pass.
7. Install, upgrade, stop, restart, crash recovery and uninstall restore pass.

The frozen C oracle and migration harness are preserved on `legacy/c-reference`. They are not part of the main production graph or release payload. When R3 behavior must be rechecked, run the pinned oracle from that branch and record the result alongside the Rust evidence.
