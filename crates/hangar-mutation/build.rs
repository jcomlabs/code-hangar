include!("../../build-support/static_crt.rs");

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../build-support/static_crt.rs");
    link_static_c_runtime();
    // The elevated helper runs from a user-writable install folder. Restrict the
    // loader's search for its static imports to System32 (LOAD_LIBRARY_SEARCH_SYSTEM32)
    // so a DLL planted next to it is never loaded elevated. The runtime half is the
    // SetDefaultDllDirectories call at the top of the helper's main().
    let windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if windows && msvc {
        println!("cargo:rustc-link-arg-bin=code-hangar-elevated=/DEPENDENTLOADFLAG:0x800");
        println!("cargo:rustc-link-arg-bin=code-hangar-release-verify=/DEPENDENTLOADFLAG:0x800");
    }
}
