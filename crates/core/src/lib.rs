//! Norlith Cleaner's platform-independent rules.
//!
//! Nothing here touches Windows. The platform crate makes the native calls and the app
//! draws the interface, both reading the tables and rules defined in this crate.

pub mod diagnostics;
pub mod import;
pub mod memory;
pub mod operations;
pub mod rail;
pub mod settings;
pub mod startup;
