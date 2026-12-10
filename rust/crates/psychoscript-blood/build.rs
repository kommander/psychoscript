//! Finds the Blood shared library (`blood/bin/libpsychoscript_blood.dylib`) and links it.
//!
//! The library is built by the Blood side of this repository (`blood/build.sh`), not by Cargo: this
//! script only points the linker at it, records the rpath so a test or example binary finds it at
//! run time, and reruns when the library changes.

use std::path::PathBuf;

fn main() {
    // `rust/crates/psychoscript-blood` -> `blood/bin`, the Blood side's output directory.
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let dir = manifest.join("../../../blood/bin");
    // An absolute path: a relative `-L` or rpath would be read from the build directory, not here.
    let dir = std::fs::canonicalize(&dir).unwrap_or(dir);
    let lib = dir.join("libpsychoscript_blood.dylib");
    if !lib.exists() {
        println!(
            "cargo:warning=psychoscript-blood: {} is not built yet (blood/bin should hold it)",
            lib.display()
        );
    }
    println!("cargo:rustc-link-search=native={}", dir.display());
    println!("cargo:rustc-link-lib=dylib=psychoscript_blood");
    println!("cargo:rustc-link-arg=-Wl,-rpath,{}", dir.display());
    println!("cargo:rerun-if-changed={}", lib.display());
}
