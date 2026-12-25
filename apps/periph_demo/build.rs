//! Link the application with the shared runtime link script
//! (`crates/ec200a-rt/link.ld`, load base 0x07330000).
//!
//! The link script is owned by `ec200a-rt`; the binary crate is the only
//! artifact that needs it, so the `-T` flag is emitted here.

use std::path::PathBuf;

fn main() {
    let manifest_dir =
        PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    // apps/periph_demo -> repo root -> crates/ec200a-rt/link.ld
    let script = manifest_dir
        .join("..")
        .join("..")
        .join("crates")
        .join("ec200a-rt")
        .join("link.ld");
    let script = script.canonicalize().unwrap_or(script);
    println!("cargo:rerun-if-changed={}", script.display());
    println!("cargo:rustc-link-arg=-T{}", script.display());
}
