//! Norlith Cleaner's platform-independent rules.
//!
//! Nothing here touches Windows. The platform crate makes the native calls and the app
//! draws the interface, both reading the tables and rules defined in this crate.

pub mod alerts;
pub mod archive;
pub mod chart;
pub mod cleanup_plan;
pub mod diagnostics;
mod ed25519;
pub mod estimate;
pub mod history;
pub mod import;
pub mod memory;
pub mod metrics;
pub mod motion;
pub mod operations;
pub mod preview;
pub mod profile_check;
pub mod rail;
pub mod report;
pub mod schedule;
pub mod settings;
pub mod sha256;
pub mod startup;
pub mod update;
pub mod update_journal;
pub mod usage;
