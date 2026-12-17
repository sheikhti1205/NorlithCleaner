//! Embeds the diagnostic executable's manifest in the MSVC link.
//!
//! The arguments are scoped to the `NorlithCleanerDiagnostic` binary target, so
//! the product executable keeps its own link line. LINK embeds its default UAC
//! fragment (`asInvoker`) unless told otherwise, so `/MANIFESTUAC:NO` is passed
//! with `/MANIFEST:EMBED` and `/MANIFESTINPUT:<file>`: without it the link would
//! carry a second `requestedExecutionLevel`. The input file is the only source
//! of the identity and the `asInvoker` / `uiAccess="false"` execution level.

use std::path::PathBuf;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=NorlithCleanerDiagnostic.manifest");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os != "windows" || target_env != "msvc" {
        return;
    }

    let manifest =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("NorlithCleanerDiagnostic.manifest");
    println!("cargo::rustc-link-arg-bin=NorlithCleanerDiagnostic=/MANIFEST:EMBED");
    println!("cargo::rustc-link-arg-bin=NorlithCleanerDiagnostic=/MANIFESTUAC:NO");
    println!(
        "cargo::rustc-link-arg-bin=NorlithCleanerDiagnostic=/MANIFESTINPUT:{}",
        manifest.display()
    );
}
