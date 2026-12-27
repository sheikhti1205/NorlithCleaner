//! Norlith Cleaner's native Windows layer.
//!
//! Everything in `norlith-core` is pure rules; this crate makes the calls into Windows
//! that those rules describe: the memory operations, the memory reading, the sign-in task,
//! the registry source for the import, and the single-instance guard.

#![cfg(windows)]

/// Whether this build of the crate includes the product's native capabilities.
///
/// The diagnostic executable asserts at compile time that this is false, so
/// feature unification cannot quietly hand a diagnostic build the cleaner code.
pub const PRODUCT_ENABLED: bool = cfg!(feature = "product");

pub mod diagnostics;
pub mod export;
#[cfg(feature = "product")]
pub mod import;
pub mod machine_log;
pub mod memory;
pub mod network;
pub mod npu;
pub mod power;
#[cfg(feature = "product")]
pub mod process;
#[cfg(feature = "product")]
pub mod schedule;
#[cfg(feature = "product")]
pub mod service;
#[cfg(feature = "product")]
pub mod service_host;
#[cfg(feature = "product")]
pub mod settings_location;
#[cfg(feature = "product")]
pub mod single_instance;
#[cfg(feature = "product")]
pub mod startup;
pub mod storage;
#[cfg(feature = "product")]
pub mod update;
#[cfg(feature = "product")]
pub mod update_helper;
#[cfg(feature = "product")]
pub mod update_journal;
#[cfg(feature = "product")]
pub mod update_staging;
#[cfg(feature = "product")]
pub mod update_swap;
pub mod usage;
#[cfg(feature = "product")]
pub mod xml;
