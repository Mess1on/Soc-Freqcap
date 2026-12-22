# Rust R4 Preview candidate publication

This publication records the latest Rust CI candidate from `Mess1on/Soc-Freqcap` main without changing the production `module.prop` or formal release channel.

- Source commit: `864c5a2f0a6ccca197d0fb49778e6dbcdbaa00c6`
- Rust CI run: `50753657210`
- Artifact: `rust-candidate` / `17417078356`
- Module candidate: `r4-preview.bin`
- Module identity: `soc_freqcap`, `V2.6 R4 Preview 3`, `versionCode=2601222`
- Daemon identity: `socfreqd 2.6 R4 Preview 3`
- Candidate artifact SHA-256: `7ad26cb0259becd066cf5dfbab62dcb2c51938004413b247670d7a63857100e2`
- Extracted module SHA-256: `102afcb962075c06fffa7bef3c66f6d8edb8f3a502b35aa0849dc627b8a3c8dd`
- Daemon SHA-256: `02cbc32d2cb23b0b7d18301a848f149d3e008852e80e597e977ae05ac5b3fa39`

## Alpha2 baseline

The device baseline archive is `Soc智能限频2.6Alpha2.zip`, module-only and without an embedded App. The hot-update delta is daemon-only; it must not replace the baseline archive or add the Beta5 App.

- Baseline archive SHA-256: `a016a89984608fceec0aca91b95406bb6bab80eb42c08a2a54fddc53d423564f`
- Baseline daemon SHA-256: `2f947886e898bf8b0e8075b7e0b39a96176d1abc165b6ee7c054832be22bb84a`

## Safety

The R4 preview is a staging candidate, not a formal Release. Upstream packaging instructions say install through a module manager and reboot; do not hot-replace. This record does not claim that the device hot update succeeded.
