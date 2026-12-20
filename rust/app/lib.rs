// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
// Generated only in the lab from the exact C definitions. No second daemon or IPC.
#[path = "../../build/oracle/rust/decision-rs/src/lib.rs"]
mod decision;
#[path = "../adaptive/mod.rs"]
mod adaptive;
#[path = "../smart/mod.rs"]
mod smart;
#[path = "../frames/mod.rs"]
mod frames;
mod opp;
mod downonly;
// Pure decisions are imported by the adapters from r4/core-crate.
mod foreground;
mod games;
mod threads;
mod nodes;
mod walt;
#[path = "../ledger/mod.rs"]
mod ledger;
#[path = "../config/mod.rs"]
mod config;
pub mod runtime;
