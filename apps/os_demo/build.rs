// ec200a-rt publishes the script in its link search path.
fn main() {
    println!("cargo:rustc-link-arg-bins=-Tec200a.ld");
    println!("cargo:rerun-if-changed=build.rs");
}
