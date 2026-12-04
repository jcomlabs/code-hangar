// Shared by the build scripts of every separate Windows program Code Hangar ships
// (the connector, the command-line tool, the elevated helper and the release verifier).
//
// Rust links Windows programs against the Visual C++ runtime DLL (VCRUNTIME140.dll)
// by default. A clean Windows doesn't have it, so those programs ended at once with
// "DLL not found" on a PC without the Visual C++ runtime installed (found in Windows
// Sandbox, 13 Nov 2026): AI apps couldn't connect and Delete permanently couldn't run.
// The desktop program was already self-contained through tauri-build, which does the
// same thing. Release packaging forbids Cargo config files and RUSTFLAGS, so this is
// done here instead of with `-C target-feature=+crt-static`.
//
// The standard library names msvcrt.lib on the linker command line. An (almost) empty
// object file with that name, found first, replaces it; the static C runtime (libcmt,
// libvcruntime) is linked instead, and the Universal C runtime stays the one Windows
// itself provides.
//
// Everything here is scoped to the package's PROGRAMS (`rustc-link-arg-bins`), never a
// `rustc-link-search`: a library package's search path reaches every crate that depends
// on it, and the first version of this file broke the linking of every test that uses
// hangar-mutation ("msvcrt.lib: invalid or corrupt file", 13 Nov 2026).
#[allow(dead_code)]
fn link_static_c_runtime() {
    let windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if !(windows && msvc) {
        return;
    }
    // The machine type of the empty object, then the rest of a COFF object that holds
    // only an empty `.drectve` section (the same bytes tauri-build writes).
    let machine: &[u8] = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86_64") => &[0x64, 0x86],
        Ok("x86") => &[0x4C, 0x01],
        _ => return,
    };
    let rest: &[u8] = &[
        1, 0, 94, 3, 96, 98, 60, 0, 0, 0, 1, 0, 0, 0, 0, 0, 132, 1, 46, 100, 114, 101, 99, 116,
        118, 101, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 60, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 10, 16, 0, 46, 100, 114, 101, 99, 116, 118, 101, 0, 0, 0, 0, 1, 0, 0, 0, 3, 0, 4,
        0, 0, 0,
    ];
    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let stub_dir = out_dir.join("static-crt");
    std::fs::create_dir_all(&stub_dir).expect("create the static-crt folder");
    let mut stub = machine.to_vec();
    stub.extend_from_slice(rest);
    std::fs::write(stub_dir.join("msvcrt.lib"), stub).expect("write the empty msvcrt.lib");
    // Searched before the LIB folders, where the real msvcrt.lib lives.
    println!("cargo:rustc-link-arg-bins=/LIBPATH:{}", stub_dir.display());
    for lib in [
        "msvcrt.lib",
        "msvcrtd.lib",
        "vcruntime.lib",
        "vcruntimed.lib",
        "libvcruntimed.lib",
        "libcmtd.lib",
        "libucrt.lib",
        "libucrtd.lib",
    ] {
        println!("cargo:rustc-link-arg-bins=/NODEFAULTLIB:{lib}");
    }
    for lib in ["libcmt.lib", "libvcruntime.lib", "ucrt.lib"] {
        println!("cargo:rustc-link-arg-bins=/DEFAULTLIB:{lib}");
    }
}
