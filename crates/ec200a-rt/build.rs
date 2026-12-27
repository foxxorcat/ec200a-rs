//! Publish the script to dependent binaries without imposing link arguments
//! on host tools or on other targets in the consumer's workspace.
use std::{env, fs, path::PathBuf};

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::copy("link.ld", out.join("ec200a.ld")).expect("export EC200A linker script");
    println!("cargo:rustc-link-search={}", out.display());
    println!("cargo:rerun-if-changed=link.ld");
}
