fn main() {
    // A custom Windows manifest, only to add `longPathAware`. Windows keeps a
    // process at MAX_PATH (260 characters) unless the machine has
    // LongPathsEnabled AND the process opts in through its manifest — the
    // registry key alone does nothing. Without this, reading a file's identity
    // failed past that depth, so the reader listed such files and then refused
    // to open them, reporting that the identity could not be verified.
    //
    // `windows/app.manifest` is tauri-build's own default with that one element
    // added, so supplying it replaces nothing.
    #[cfg(windows)]
    {
        let windows = tauri_build::WindowsAttributes::new()
            .app_manifest(include_str!("windows/app.manifest"));
        tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows))
            .expect("failed to run tauri-build");
    }
    #[cfg(not(windows))]
    tauri_build::build();
}
