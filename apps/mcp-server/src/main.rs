//! `code-hangar-mcp` — the standalone connected-AI-app server.
//!
//! An AI app (Claude, Cursor, Codex, …) launches this as a child process and
//! speaks the Model Context Protocol over stdin/stdout. The process:
//!   1. requires its per-app token in `CODEHANGAR_MCP_TOKEN` (fails closed otherwise);
//!   2. asks Windows for this user's Roaming AppData known folder and accepts
//!      only Code Hangar's exact existing SQLCipher catalog there. An explicit
//!      `CODEHANGAR_DB_PATH` is a pin that must equal that allowlisted path;
//!   3. authenticates against that catalog through a read-only SQLCipher
//!      connection before creating a lock or opening anything writable;
//!   4. serves MCP over stdio via `hangar-mcp`, whose every call runs through
//!      hangar-api's authenticated, scope/project-gated, audited dispatch.
//!
//! stdout is reserved for the JSON-RPC stream. Every diagnostic goes to stderr.

#[cfg(test)]
extern crate hangar_test_fixtures as _;

// Only debug builds stop a test before a real Windows question or sign-in window
// (`hangar_core::native_questions_forbidden`), so tests that link hangar-api never build
// with --release.
#[cfg(all(test, not(debug_assertions)))]
compile_error!("Tests that link hangar-api must not be built with --release: a release test build can open real Windows questions. Run them without --release.");

use std::ffi::OsString;
use std::path::PathBuf;

use hangar_api::key_requests::WipedOnDrop;
use hangar_api::{pin_existing_connector_catalog, AppState};
use hangar_mcp::ConnectedAppServer;

fn main() {
    // The current folder can be one somebody else filled (a cloned project, a downloaded
    // folder): never load a library from it.
    #[cfg(windows)]
    // SAFETY: an empty, NUL-terminated string, which only takes that folder out of the search.
    unsafe {
        windows_sys::Win32::System::LibraryLoader::SetDllDirectoryW([0_u16].as_ptr());
    }
    // Before any thread can touch the encrypted catalog: no OpenSSL teardown at exit.
    hangar_api::init_crypto();
    if let Err(_error) = run() {
        // This process is spawned by another AI app, whose stderr may be kept
        // in that app's own logs. Backend errors can contain the Windows user
        // name, inventory path or request content, so emit only a fixed status.
        eprintln!("code-hangar-mcp: failed to start or stopped; raw details were not logged.");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    // The per-app token is mandatory: without it there is nothing to authenticate
    // and the server must not start.
    let raw_token = WipedOnDrop::new(std::env::var("CODEHANGAR_MCP_TOKEN").map_err(|_| {
        "CODEHANGAR_MCP_TOKEN is not set. Code Hangar launches this server with its \
         per-app token; do not run it by hand."
            .to_string()
    })?);
    let token = WipedOnDrop::new(raw_token.trim().to_string());
    if token.is_empty() {
        return Err(
            "CODEHANGAR_MCP_TOKEN is not set. Code Hangar launches this server with its \
             per-app token; do not run it by hand."
                .to_string(),
        );
    }
    drop(raw_token);
    // The child process no longer needs the inherited copy after taking ownership;
    // do not leave it available to later code or an accidental child process.
    std::env::remove_var("CODEHANGAR_MCP_TOKEN");

    let db_path = resolve_db_path_from(
        std::env::var_os("CODEHANGAR_DB_PATH"),
        trusted_catalog_path()?,
    )?;
    eprintln!("code-hangar-mcp: opening the encrypted inventory.");

    // Keep this guard alive across the whole blocking stdio server: its handles
    // deny delete/rename sharing for the data directory, database and DPAPI key.
    let catalog = pin_existing_connector_catalog(&db_path)?;
    let state = AppState::open_connected_app(&catalog, token.as_str())?;

    eprintln!("code-hangar-mcp: ready; serving MCP over stdio.");
    let server = ConnectedAppServer::new(state, token);
    let served = server.run_stdio();
    // stdin closed (or the transport failed): before main returns, stop the threads the
    // session left running (a scan) and wait for them, at most
    // SHUTDOWN_WAIT, so none still uses the encrypted catalog while the process exits.
    server.shutdown();
    served.map_err(|error| format!("stdio transport failed: {error}"))
}

/// Accept only the catalog path derived from Windows' trusted known-folder API.
/// The environment variable is a consistency pin written by Code Hangar's app
/// registration, never authority to select another database.
fn resolve_db_path_from(explicit: Option<OsString>, expected: PathBuf) -> Result<PathBuf, String> {
    if let Some(explicit) = explicit {
        let path = PathBuf::from(explicit);
        if !path.as_os_str().is_empty() && path != expected {
            return Err(
                "CODEHANGAR_DB_PATH does not name Code Hangar's allowlisted catalog.".to_string(),
            );
        }
    }
    Ok(expected)
}

#[cfg(windows)]
fn trusted_catalog_path() -> Result<PathBuf, String> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_RoamingAppData, SHGetKnownFolderPath};

    let mut raw = std::ptr::null_mut::<u16>();
    // SAFETY: `raw` is a valid out pointer. A null token asks for the current
    // process user's known folder; Windows allocates the returned NUL-terminated
    // string with the COM task allocator, which is released below.
    let status = unsafe {
        SHGetKnownFolderPath(&FOLDERID_RoamingAppData, 0, std::ptr::null_mut(), &mut raw)
    };
    if status < 0 || raw.is_null() {
        return Err("Windows could not identify this user's Roaming AppData folder.".to_string());
    }
    let mut len = 0_usize;
    // SAFETY: SHGetKnownFolderPath returned a non-null NUL-terminated UTF-16
    // string. Scan only to its terminator before copying it into an OsString.
    while unsafe { *raw.add(len) } != 0 {
        len += 1;
    }
    // SAFETY: the first `len` code units belong to the returned allocation.
    let roaming = PathBuf::from(OsString::from_wide(unsafe {
        std::slice::from_raw_parts(raw, len)
    }));
    // SAFETY: `raw` is the allocation returned by SHGetKnownFolderPath.
    unsafe { CoTaskMemFree(raw.cast()) };
    if roaming.as_os_str().is_empty() || !roaming.is_absolute() {
        return Err("Windows returned an invalid Roaming AppData folder.".to_string());
    }
    Ok(roaming
        .join("local.codehangar.desktop")
        .join("codehangar.sqlite3"))
}

#[cfg(not(windows))]
fn trusted_catalog_path() -> Result<PathBuf, String> {
    Err("The Code Hangar connected-app server is available only on Windows.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_explicit_catalog_pin_is_accepted() {
        let expected = PathBuf::from(
            r"C:\Users\someone\AppData\Roaming\local.codehangar.desktop\codehangar.sqlite3",
        );
        let path = resolve_db_path_from(Some(expected.clone().into_os_string()), expected.clone())
            .unwrap();
        assert_eq!(path, expected);
    }

    #[test]
    fn arbitrary_explicit_database_is_refused() {
        let expected = PathBuf::from(
            r"C:\Users\someone\AppData\Roaming\local.codehangar.desktop\codehangar.sqlite3",
        );
        assert!(resolve_db_path_from(
            Some(OsString::from(r"D:\victim\unrelated.sqlite3")),
            expected,
        )
        .is_err());
    }

    #[test]
    fn missing_or_empty_explicit_pin_uses_the_allowlisted_catalog() {
        let expected = PathBuf::from(
            r"C:\Users\someone\AppData\Roaming\local.codehangar.desktop\codehangar.sqlite3",
        );
        assert_eq!(
            resolve_db_path_from(None, expected.clone()).unwrap(),
            expected
        );
        assert_eq!(
            resolve_db_path_from(Some(OsString::new()), expected.clone()).unwrap(),
            expected
        );
    }

    #[cfg(windows)]
    #[test]
    fn trusted_catalog_comes_from_the_windows_known_folder() {
        let path = trusted_catalog_path().unwrap();
        assert!(path.is_absolute());
        assert_eq!(
            path.file_name(),
            Some(std::ffi::OsStr::new("codehangar.sqlite3"))
        );
        assert_eq!(
            path.parent().and_then(|parent| parent.file_name()),
            Some(std::ffi::OsStr::new("local.codehangar.desktop"))
        );
    }
}
