include!("../../build-support/static_crt.rs");

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../build-support/static_crt.rs");
    link_static_c_runtime();
}
