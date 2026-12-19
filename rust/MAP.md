# socfreqd → Rust · migration ledger

Reference: Mess1on/Soc-Freqcap `fdd0db7f12730c608be89bec0bb85456dbd9b7f6` (unchanged). Goal: replace the entire daemon incrementally. The Android client, API, installer, ktufps and cloud service are outside this port. No firmware/OTA or production cutover. Retain `src/` as the oracle. Generated temporary adapters must disappear before lift.

## Wave 1 claims (2026-12-19 18:17 +08)

- b41d: `rust/ci`, `rust/app`, `rust/decision`, `rust/oracle`, `.github/workflows/soc-rust.yml`: CLI entry, CPU/GPU caps, energy and limiter rules; rust-anything record, diff and gate; compare against Linux C tests and link Android ARM64.
- adaptive: `rust/adaptive/`: battery/PSI/thermal state transitions in `adapt.c`. Cross-check full structs and sequences.
- frames: `rust/frames/`: FAS computation in `fas_plan.h`. Compare real samples and state transitions.
- smart: `rust/smart/`: six-state CPU/GPU model in `socfreqd.c`. Compare inputs, envelopes, state streaks.

## R4 / active claims (2026-12-20 06:24 +08)

Current behavior oracle: the R3 final `build/cap` of 05157a21d8be567338cff12d5e0c11529425ffcc, not just the historical C policy. Scope is `socfreqd`. Original installer/API/Android and standalone frame-tool contracts remain externally visible. Do not change the R3 binaries on device, override any failed check, or equate the decision unit gate with whole-app lift.

- b41d/core: `r4/core-crate`, temporary `rust/app` adapters, `rust/ci`, R4 runtime integration and app replay, CPU/GPU golden and differential cases. Claimed.
- b41d/events: `r4/events` only. CPU limit tracepoint schema, read-only event I/O, explicit backend selection, failure and drain accounting. Claimed.
- b41d/assets: `r4/resources` only. CLI score/icon/iconpath/label/labels under bounded resource and ZIP parsing. Claimed.
- b41d/device: `r4/device` only. CPU/GPU detection, constrained Max transactions, recovery and handback in isolated fixtures. Claimed.

A claim is not a successful gate. Remaining obligations are recorded per verified run; no hand-written attestation or waiver.

## Open

Android state capture & recovery (`sched_string_journal.h`, `cap_journal.h`, `msm_owned.h`, `cpu_snapshot.h`), scheduler and timers (`thread_alloc.h`, `thread_owner.h`, `thread_plan.h`, `screen_events.h`), Android I/O and sampling (`gpu_boost.h`, `scan_camera.h`, `sleep_cap.h`, `ktune_plan.h`, `ktune_runtime.h`, `fas_window.h`, `fas_probe.h`, `fas_runtime.h`), configuration and learning, foreground and lifecycle in `socfreqd.c`, APK resources (`icon.c`, `appinfo.c`), remaining energy, profile and AI functions (`daily_energy.h`, `kin_profile.h`, `ai_app_caps.h`). See the CI analysis, replay logs and native tests for actual coverage. A green unit does not certify the daemon. No claim of pure Rust until the reference fallback is removed, obligations are closed, and lift and device checks pass.
