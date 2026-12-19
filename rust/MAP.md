# socfreqd → Rust · migration ledger

Reference: Mess1on/Soc-Freqcap `fdd0db7f12730c608be89bec0bb85456dbd9b7f6` (unchanged). Goal: replace the entire daemon incrementally. The Android client, API, installer, ktufps and cloud service are outside this port. No firmware/OTA or production cutover. Retain `src/` as the oracle. Generated temporary adapters must disappear before lift.

## Wave 1 claims (2026-12-19 18:17 +08)

- b41d: `rust/ci`, `rust/app`, `rust/decision`, `rust/oracle`, `.github/workflows/soc-rust.yml`: CLI entry, CPU/GPU caps, energy and limiter rules; rust-anything record, diff and gate; compare against Linux C tests and link Android ARM64.
- adaptive: `rust/adaptive/`: battery/PSI/thermal state transitions in `adapt.c`. Cross-check full structs and sequences.
- frames: `rust/frames/`: FAS computation in `fas_plan.h`. Compare real samples and state transitions.
- smart: `rust/smart/`: six-state CPU/GPU model in `socfreqd.c`. Compare inputs, envelopes, state streaks.

## Open

Android state capture & recovery (`sched_string_journal.h`, `cap_journal.h`, `msm_owned.h`, `cpu_snapshot.h`), scheduler and timers (`thread_alloc.h`, `thread_owner.h`, `thread_plan.h`, `screen_events.h`), Android I/O and sampling (`gpu_boost.h`, `scan_camera.h`, `sleep_cap.h`, `ktune_plan.h`, `ktune_runtime.h`, `fas_window.h`, `fas_probe.h`, `fas_runtime.h`), configuration and learning, foreground and lifecycle in `socfreqd.c`, APK resources (`icon.c`, `appinfo.c`), remaining energy, profile and AI functions (`daily_energy.h`, `kin_profile.h`, `ai_app_caps.h`). See the CI analysis, replay logs and native tests for actual coverage. A green unit does not certify the daemon. No claim of pure Rust until the reference fallback is removed, obligations are closed, and lift and device checks pass.
