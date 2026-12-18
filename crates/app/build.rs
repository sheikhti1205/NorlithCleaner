//! Embeds each executable's own manifest in the MSVC link.
//!
//! The product and the diagnostic each explicitly embed their own manifest
//! file, and every argument is scoped to one binary target with
//! `rustc-link-arg-bin`, so neither executable can pick up the other's file.
//! Each link passes `/MANIFEST:EMBED` with `/MANIFESTINPUT:<file>` to embed the
//! named file, and `/MANIFESTUAC:NO` so the linker's own UAC fragment cannot
//! add a second `requestedExecutionLevel` beside the one the input manifest
//! already states.
//!
//! The product build embeds no readable manifest without these arguments, so
//! the input file is the only source of its identity and of the
//! `requireAdministrator` / `uiAccess="false"` execution level.

use std::path::PathBuf;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=NorlithCleaner.manifest");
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

    let product_manifest =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("NorlithCleaner.manifest");
    println!("cargo::rustc-link-arg-bin=NorlithCleaner=/MANIFEST:EMBED");
    println!("cargo::rustc-link-arg-bin=NorlithCleaner=/MANIFESTUAC:NO");
    println!(
        "cargo::rustc-link-arg-bin=NorlithCleaner=/MANIFESTINPUT:{}",
        product_manifest.display()
    );
}
