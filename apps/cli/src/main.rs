#[cfg(test)]
extern crate hangar_test_fixtures as _;

fn main() {
    // The current folder can be one somebody else filled (a cloned project, a downloaded
    // folder): never load a library from it.
    #[cfg(windows)]
    // SAFETY: an empty, NUL-terminated string, which only takes that folder out of the search.
    unsafe {
        windows_sys::Win32::System::LibraryLoader::SetDllDirectoryW([0_u16].as_ptr());
    }
    let code = code_hangar_cli::run(std::env::args_os());
    std::process::exit(code);
}
