fn main() {
    // This must stay the first thing the helper does: it runs elevated from a
    // user-writable install folder, so DLLs are only ever loaded from System32
    // (never the application directory, the working directory or PATH). The
    // import-time half of the same rule is the /DEPENDENTLOADFLAG link argument
    // in build.rs. If the restriction cannot be applied, do nothing at all.
    if !restrict_dll_search_to_system32() {
        eprintln!("Code Hangar elevated helper refused the one-shot invocation");
        std::process::exit(1);
    }
    if hangar_mutation::run_elevated_helper_cli(std::env::args_os().skip(1)).is_err() {
        // Do not echo command-line values, capabilities, paths, handles, nonces
        // or key material from the elevated boundary.
        eprintln!("Code Hangar elevated helper refused the one-shot invocation");
        std::process::exit(1);
    }
}

#[cfg(windows)]
fn restrict_dll_search_to_system32() -> bool {
    use windows_sys::Win32::System::LibraryLoader::{
        SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    // SAFETY: plain Win32 call with a constant flag and no pointers.
    unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) != 0 }
}

#[cfg(not(windows))]
fn restrict_dll_search_to_system32() -> bool {
    true
}
