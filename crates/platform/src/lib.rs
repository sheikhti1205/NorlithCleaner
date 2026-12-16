//! Norlith Cleaner's native Windows layer.
//!
//! Everything in `norlith-core` is pure rules; this crate makes the calls into Windows
//! that those rules describe: the memory operations, the memory reading, the sign-in task,
//! the registry source for the import, and the single-instance guard.

#![cfg(windows)]

pub mod diagnostics;
pub mod import;
pub mod memory;
pub mod settings_location;
pub mod single_instance;
pub mod startup;
pub mod xml;
