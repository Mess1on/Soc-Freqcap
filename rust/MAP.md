# socfreqd → Rust · migration ledger

Reference: Mess1on/Soc-Freqcap `fdd0db7f12730c608be89bec0bb85456dbd9b7f6` (unchanged). Goal: replace the entire daemon incrementally. The Android client, API, installer and cloud service are outside this port. No firmware/OTA or production cutover. Retain `src/` as the oracle. Generated temporary adapters must disappear before lift.

## Wave 1 claims (2026-12-19 18:17 +08)

- b41d: `rust/ci`, `rust/app`, `rust/decision`, `rust/oracle`, `.github/workflows/soc-rust.yml`: CLI entry, CPU/GPU caps, energy and limiter rules; rust-anything record, diff and gate; compare against Linux C tests and link Android ARM64.
- adaptive: `rust/adaptive/`: battery/PSI/thermal state transitions in `adapt.c`. Cross-check full structs and sequences.
- frames: `rust/frames/`: FAS computation in `fas_plan.h`. Compare real samples and state transitions.
- smart: `rust/smart/`: six-state CPU/GPU model in `socfreqd.c`. Compare inputs, envelopes, state streaks.

## R4 / active claims (2026-12-20 06:24 +08)

Current behavior oracle: the R3 final `build/cap` of 05157a21d8be567338cff12d5e0c11529425ffcc, not just the historical C policy. Scope is `socfreqd`. Original installer/API/Android and FAS observation contracts remain externally visible; the standalone ktufps/frame-submit probe is removed and is not part of the new contract. Do not change the R3 binaries on device, override any failed check, or equate the decision unit gate with whole-app lift.

- b41d/core: `r4/core-crate`, temporary `rust/app` adapters, `rust/ci`, R4 runtime integration and app replay, CPU/GPU golden and differential cases. Claimed.
- b41d/events: `r4/events` only. CPU limit tracepoint schema, read-only event I/O, explicit backend selection, failure and drain accounting. Claimed.
- b41d/assets: `r4/resources` only. CLI score/icon/iconpath/label/labels under bounded resource and ZIP parsing. Claimed.
- b41d/device: `r4/device` only. CPU/GPU detection, constrained Max transactions, recovery and handback in isolated fixtures. Claimed.

A claim is not a successful gate. Remaining obligations are recorded per verified run; no hand-written attestation or waiver.

## R4 / integration (2026-12-20 09:34 +08)

- b41d: `r4/runtime`, `r4/{foreground,sensors,fas,diagnostics}`, `r4/oracle` and `rust/ci`.
  [Checkpoint 22](https://github.com/Mess1on/Soc-Freqcap/actions/runs/50564434601) built
  the independent Rust ELF (`out/r4/socfreqd-preview`). Its host and ARM64 replays match
  28/28. The measured front door has zero fallback **on those cases**. The separate
  offline model matched 266 rows across the 16 `adapt.h` APIs; that is not a proof
  that all exports are bridged to `sf-sensors`.
- Isolated ARM64 guest, preview SHA-256 `12cd892892a0a85b14b36e7b199aff0da3ad9c9abf677944c3292c542760c2a8`:
  reloading looser limits, game handback, SIGKILL recovery, pause, restart and uninstall passed.
  No real device installation. A guest script exercises real ELF control flow, not real QoS.
- b41d/install: claim `rust/ci/installer.py`, `rust/ci/module.sh`, `r4/oracle/validate.sh`;
  cover install/upgrade and prove the identity of the selected independent binary without
  changing the signing path or the default R3 payload. `candidate/socfreqd` remains hybrid.
- b41d/CLI: claim `r4/appcases.jsonl` and lab input isolation; add lifecycle replay only
  when the same case is safe for both commands. Preserve the original case files.
- Rollout blocked: 27 exports, 5 commands, 6 families, no attestations or waivers.
  See `out/r4/{wired-check.json,lift.json}` from the specific CI run. Unknown CLI arguments
  intentionally fail closed in the standalone binary, unlike the R3 startup fallback.

## R4 / thermal and resources (2026-12-20 09:42 +08)

- b41d/thermal: `r4/sensors/src/thermal_type.rs`, `r4/oracle/thermal.sh` and the
  `rust/ci/r4-review.sh` job. Claim `export:src/adapt.c#thermal_type_ok` only.
  The stateful getters are not proven by their initial values. Other exports
  stay open, including those whose pointers cannot cross the tool's C bridge.
- b41d/resources: `r4/oracle/resources/` covers the five `SF_TEST`-only
  resource functions separately. These are not production CLI cases.

## R4 / original appinfo API

- b41d/metadata: `src/appinfo.c` remains frozen. Compare `appinfo_label` and
  `appinfo_iconpath` through their real typed C signatures, with a controlled
  set of input paths, a real output buffer, and both successful and missing
  resources. Compare the return and the entire resulting buffer, not just
  the printable string. Production and the Rust bridge share `sf-resources`.
- No automatic conclusion for stdin loops, test-only wrappers or the six
  human-reviewed completeness families. Keep the CLI and SF_TEST suites.

## Open

Android state capture & recovery (`sched_string_journal.h`, `cap_journal.h`, `msm_owned.h`, `cpu_snapshot.h`), scheduler and timers (`thread_alloc.h`, `thread_owner.h`, `thread_plan.h`, `screen_events.h`), Android I/O and sampling (`gpu_boost.h`, `scan_camera.h`, `sleep_cap.h`, `ktune_plan.h`, `ktune_runtime.h`, `fas_window.h`, `fas_probe.h`, `fas_runtime.h`), configuration and learning, foreground and lifecycle in `socfreqd.c`, APK resources (`icon.c`, `appinfo.c`), remaining energy, profile and AI functions (`daily_energy.h`, `kin_profile.h`, `ai_app_caps.h`). See the CI analysis, replay logs and native tests for actual coverage. A green unit does not certify the daemon. No claim of pure Rust until the reference fallback is removed, obligations are closed, and lift and device checks pass.

## Preview 2 / independent build lane

`preview` uses an allowlisted Rust-only project tree, not `build/cap`, `rust/app`, a root ELF or a prebuilt R3 payload. `parity` keeps the R3 host and independent byte-for-byte replay. The 2601220 snapshot recorded 29 open entries and six incomplete families. For this revision inspect the actual whole-summary and lift reports. The battery scalar bridge invokes the original pointer-based function through a checked view and reuses the production Rust implementation; this does not retire the original pointer ABI. The isolated live/boot tests are not automatic CLI bindings. No waivers, manual attestations or production promotion.
