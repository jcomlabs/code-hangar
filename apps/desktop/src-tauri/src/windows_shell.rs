use hangar_core::ShellIntegrationStatus;

#[cfg(windows)]
mod platform {
    use super::ShellIntegrationStatus;
    use std::io;
    use std::path::{Path, PathBuf};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{
        CreateMutexW, ReleaseMutex, WaitForSingleObject, INFINITE,
    };
    use windows_sys::Win32::UI::Shell::{
        SHChangeNotify, ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_INVOKEIDLIST,
        SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHELLEXECUTEINFOW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_NONE};
    use winreg::{RegKey, RegValue};

    const PREFERENCES_KEY: &str = r"Software\JCOM Labs\Code Hangar\ShellIntegration";
    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const RUN_VALUE_NAME: &str = "Code Hangar";
    const CAPABILITIES_KEY: &str = r"Software\JCOM Labs\Code Hangar\Capabilities";
    const REGISTERED_APPLICATIONS_KEY: &str = r"Software\RegisteredApplications";
    const REGISTERED_APPLICATION_NAME: &str = "Code Hangar";
    const PROG_ID: &str = "CodeHangar.Markdown";
    const PROG_ID_KEY: &str = r"Software\Classes\CodeHangar.Markdown";
    const TEXT_CONTEXT_KEY: &str = r"Software\Classes\SystemFileAssociations\text\shell\CodeHangar";
    const DIRECTORY_CONTEXT_KEY: &str = r"Software\Classes\Directory\shell\CodeHangar";
    const DIRECTORY_BACKGROUND_KEY: &str =
        r"Software\Classes\Directory\Background\shell\CodeHangar";
    const MARKDOWN_EXTENSIONS: [&str; 3] = [".md", ".markdown", ".mdx"];

    /// Serialises the desktop and every Code Hangar installer/uninstaller in
    /// this Windows logon session. Registry keys have no compare-and-delete
    /// primitive, so ownership must be checked while cooperating writers are
    /// excluded. Unknown values and subkeys are still preserved below.
    struct ShellMutationMutex(HANDLE);

    impl ShellMutationMutex {
        const NAME: &'static str = "Local\\JCOMLabs.CodeHangar.ShellIntegration.v1";

        fn acquire() -> Result<Self, String> {
            let name = wide(Self::NAME);
            // SAFETY: `name` is a live NUL-terminated UTF-16 buffer. This
            // guard owns and closes the returned handle.
            let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
            if handle.is_null() {
                return Err(
                    "Code Hangar couldn't lock its Windows integration safely. Nothing was changed."
                        .to_string(),
                );
            }
            // SAFETY: `handle` is a mutex handle. WAIT_ABANDONED also grants
            // ownership after an interrupted installer or app process.
            let wait = unsafe { WaitForSingleObject(handle, INFINITE) };
            if wait != WAIT_OBJECT_0 && wait != WAIT_ABANDONED {
                // SAFETY: the handle is valid but was not acquired.
                unsafe { CloseHandle(handle) };
                return Err(
                    "Code Hangar couldn't lock its Windows integration safely. Nothing was changed."
                        .to_string(),
                );
            }
            Ok(Self(handle))
        }
    }

    impl Drop for ShellMutationMutex {
        fn drop(&mut self) {
            // SAFETY: this guard owns both the mutex and its kernel handle.
            unsafe {
                let _ = ReleaseMutex(self.0);
                let _ = CloseHandle(self.0);
            }
        }
    }

    pub fn status() -> Result<ShellIntegrationStatus, String> {
        let owner = read_string(PREFERENCES_KEY, "OwnerExecutable");
        let current = current_executable()?;
        let owned_by_current = owner
            .as_deref()
            .is_some_and(|value| same_windows_path(value, &current));
        let markdown_preference = read_dword(PREFERENCES_KEY, "MarkdownEnabled") == Some(1);
        let context_preference = read_dword(PREFERENCES_KEY, "ContextMenuEnabled") == Some(1);
        let markdown_registered = owner.as_deref().is_some_and(|executable| {
            markdown_preference && markdown_registration_matches(executable)
        });
        let context_menu_registered = owner.as_deref().is_some_and(|executable| {
            context_preference && context_registration_matches(executable)
        });
        let run_command = read_string(RUN_KEY, RUN_VALUE_NAME);
        let run_owner = run_command
            .as_deref()
            .and_then(background_run_owner)
            .map(ToString::to_string);
        let run_owned_by_current = run_owner
            .as_deref()
            .is_some_and(|value| same_windows_path(value, &current));

        Ok(ShellIntegrationStatus {
            available: true,
            markdown_registered,
            context_menu_registered,
            run_at_login: run_command.is_some(),
            run_at_login_owned_by_current_edition: run_owned_by_current,
            run_at_login_owner_executable: run_owner,
            background_refresh_enabled: true,
            close_to_tray: true,
            owned_by_current_edition: owned_by_current,
            default_guide_pending: markdown_registered
                && read_dword(PREFERENCES_KEY, "DefaultGuidePending") == Some(1),
            owner_executable: owner,
        })
    }

    pub fn set(markdown: bool, context_menu: bool) -> Result<ShellIntegrationStatus, String> {
        let _mutation = ShellMutationMutex::acquire()?;
        let previous = status()?;
        let executable = current_executable()?;
        assert_shell_owner_or_vacant(&executable)?;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (preferences, _) = hkcu
            .create_subkey(PREFERENCES_KEY)
            .map_err(registry_error("save your File Explorer choices"))?;
        // Claim the fixed Code Hangar registry namespace before creating any
        // command entries. If a later write fails, a retry by this exact
        // executable can repair the partial state; another installed edition
        // will refuse to overwrite it.
        if markdown || context_menu {
            preferences
                .set_value("OwnerExecutable", &executable)
                .map_err(registry_error(
                    "record which Code Hangar set up File Explorer",
                ))?;
        }
        if markdown {
            register_markdown(&executable)?;
        } else {
            unregister_markdown(&executable)?;
        }
        if context_menu {
            register_context_menu(&executable)?;
        } else {
            unregister_context_menu(&executable)?;
        }

        preferences
            .set_value("MarkdownEnabled", &u32::from(markdown))
            .map_err(registry_error("save your Markdown choice"))?;
        preferences
            .set_value("ContextMenuEnabled", &u32::from(context_menu))
            .map_err(registry_error("save your right-click menu choice"))?;
        if !markdown && !context_menu {
            let _ = delete_string_value_if_matches(&preferences, "OwnerExecutable", &executable)?;
        }
        let guide_pending =
            markdown && (previous.default_guide_pending || !previous.markdown_registered);
        preferences
            .set_value("DefaultGuidePending", &u32::from(guide_pending))
            .map_err(registry_error("save the Default Apps reminder"))?;

        notify_shell();
        let current = status()?;
        if current.markdown_registered != markdown
            || current.context_menu_registered != context_menu
            || ((markdown || context_menu) && !current.owned_by_current_edition)
        {
            return Err(
                "Windows did not retain the exact File Explorer registration Code Hangar wrote. Review the current settings and try again."
                    .to_string(),
            );
        }
        Ok(current)
    }

    pub fn set_run_at_login(enabled: bool) -> Result<ShellIntegrationStatus, String> {
        let _mutation = ShellMutationMutex::acquire()?;
        let executable = current_executable()?;
        let expected_command = background_run_command(&executable);
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (run, _) = hkcu
            .create_subkey(RUN_KEY)
            .map_err(registry_error("open the Start with Windows setting"))?;
        let existing = run.get_value::<String, _>(RUN_VALUE_NAME).ok();
        let existing_owner = existing.as_deref().and_then(background_run_owner);
        let owned_by_current =
            existing_owner.is_some_and(|owner| same_windows_path(owner, &executable));
        if existing.is_some() && !owned_by_current {
            let owner = existing_owner.unwrap_or("another program");
            return Err(format!(
                "The other version of Code Hangar ({owner}) is set to start with Windows. Open that version to change it."
            ));
        }
        if enabled {
            run.set_value(RUN_VALUE_NAME, &expected_command)
                .map_err(registry_error("turn on Start with Windows"))?;
        } else if existing.is_some() {
            let _ = delete_string_value_if_matches(&run, RUN_VALUE_NAME, &expected_command)?;
        }
        status()
    }

    pub fn dismiss_default_guide() -> Result<ShellIntegrationStatus, String> {
        let _mutation = ShellMutationMutex::acquire()?;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (preferences, _) = hkcu
            .create_subkey(PREFERENCES_KEY)
            .map_err(registry_error("open your File Explorer choices"))?;
        preferences
            .set_value("DefaultGuidePending", &0_u32)
            .map_err(registry_error("hide the Default Apps reminder"))?;
        status()
    }

    pub fn open_default_apps() -> Result<(), String> {
        // A test run never opens a Windows window.
        if hangar_api::native_question::questions_forbidden() {
            return Err(hangar_api::native_question::test_refusal());
        }
        let verb = wide("open");
        let target = wide("ms-settings:defaultapps");
        // SAFETY: the struct is zeroed and then filled with its size and NUL-terminated
        // buffers that live for the duration of the call. The target is a fixed Windows
        // Settings URI, never input.
        let opened = unsafe {
            let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
            // DV-8: on failure Windows shows no error box of its own (it would be owned
            // by the main window from this worker thread); Code Hangar says what failed.
            info.fMask = SEE_MASK_FLAG_NO_UI;
            info.hwnd = hangar_api::native_question::owner_window() as _;
            info.lpVerb = verb.as_ptr();
            info.lpFile = target.as_ptr();
            info.nShow = SW_SHOWNORMAL;
            ShellExecuteExW(&mut info)
        };
        if opened == 0 {
            return Err(
                "Windows couldn't open Default Apps. Open Settings › Apps › Default apps yourself."
                    .to_string(),
            );
        }
        Ok(())
    }

    /// Open the Recycle Bin's Properties in Windows. A drive's Recycle Bin settings exist
    /// only once Windows has made them (on a new Windows, often not yet); Code Hangar
    /// doesn't send files to the Recycle Bin without knowing its size limit, and opening
    /// this window and pressing OK makes them. It changes nothing by itself.
    pub fn open_recycle_bin_properties() -> Result<(), String> {
        if hangar_api::native_question::questions_forbidden() {
            return Err(hangar_api::native_question::test_refusal());
        }
        let verb = wide("properties");
        // The Recycle Bin's fixed shell folder, never input.
        let target = wide("::{645FF040-5081-101B-9F08-00AA002F954E}");
        // SAFETY: the struct is zeroed and then filled with its size and NUL-terminated
        // buffers that live for the duration of the call.
        let opened = unsafe {
            let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
            // DV-8: no Windows error box on failure; Code Hangar's own text says so.
            info.fMask = SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI;
            // Owned by the main window: the Properties window opens in front of it.
            info.hwnd = hangar_api::native_question::owner_window() as _;
            info.lpVerb = verb.as_ptr();
            info.lpFile = target.as_ptr();
            info.nShow = SW_SHOWNORMAL;
            ShellExecuteExW(&mut info)
        };
        if opened == 0 {
            return Err("Windows couldn't open the Recycle Bin's properties. Right-click the Recycle Bin on the desktop, choose Properties, then OK.".to_string());
        }
        Ok(())
    }

    fn register_markdown(executable: &str) -> Result<(), String> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (registered, _) = hkcu
            .create_subkey(REGISTERED_APPLICATIONS_KEY)
            .map_err(registry_error("add Code Hangar to the Windows app list"))?;
        registered
            .set_value(REGISTERED_APPLICATION_NAME, &CAPABILITIES_KEY)
            .map_err(registry_error("add Code Hangar to the Windows app list"))?;

        let (capabilities, _) = hkcu
            .create_subkey(CAPABILITIES_KEY)
            .map_err(registry_error("add Code Hangar to the Windows app list"))?;
        capabilities
            .set_value("ApplicationName", &"Code Hangar")
            .map_err(registry_error("add Code Hangar to the Windows app list"))?;
        capabilities
            .set_value(
                "ApplicationDescription",
                &"Find, read and safely clean up your AI coding projects",
            )
            .map_err(registry_error("add Code Hangar to the Windows app list"))?;
        let (associations, _) =
            capabilities
                .create_subkey("FileAssociations")
                .map_err(registry_error(
                    "add Code Hangar to Open with for Markdown files",
                ))?;
        for extension in MARKDOWN_EXTENSIONS {
            associations
                .set_value(extension, &PROG_ID)
                .map_err(registry_error(
                    "add Code Hangar to Open with for Markdown files",
                ))?;
            let (open_with, _) = hkcu
                .create_subkey(format!(r"Software\Classes\{extension}\OpenWithProgids"))
                .map_err(registry_error(
                    "add Code Hangar to Open with for Markdown files",
                ))?;
            open_with
                .set_raw_value(
                    PROG_ID,
                    &RegValue {
                        bytes: Vec::new().into(),
                        vtype: REG_NONE,
                    },
                )
                .map_err(registry_error(
                    "add Code Hangar to Open with for Markdown files",
                ))?;
        }

        let (prog_id, _) = hkcu.create_subkey(PROG_ID_KEY).map_err(registry_error(
            "add Code Hangar to Open with for Markdown files",
        ))?;
        prog_id
            .set_value("", &"Markdown document")
            .map_err(registry_error(
                "add Code Hangar to Open with for Markdown files",
            ))?;
        prog_id
            .set_value("FriendlyTypeName", &"Markdown document")
            .map_err(registry_error(
                "add Code Hangar to Open with for Markdown files",
            ))?;
        let (icon, _) = prog_id
            .create_subkey("DefaultIcon")
            .map_err(registry_error(
                "add Code Hangar to Open with for Markdown files",
            ))?;
        icon.set_value("", &format!("\"{executable}\",0"))
            .map_err(registry_error(
                "add Code Hangar to Open with for Markdown files",
            ))?;
        let (command, _) = prog_id
            .create_subkey(r"shell\open\command")
            .map_err(registry_error(
                "add Code Hangar to Open with for Markdown files",
            ))?;
        command
            .set_value("", &open_command(executable, "%1"))
            .map_err(registry_error(
                "add Code Hangar to Open with for Markdown files",
            ))?;
        Ok(())
    }

    fn unregister_markdown(executable: &str) -> Result<(), String> {
        assert_shell_owner_or_vacant(executable)?;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        remove_markdown_prog_id_exact(&hkcu, executable)?;
        remove_capabilities_exact(&hkcu)?;
        if let Ok(registered) =
            hkcu.open_subkey_with_flags(REGISTERED_APPLICATIONS_KEY, KEY_READ | KEY_WRITE)
        {
            if registered
                .get_value::<String, _>(REGISTERED_APPLICATION_NAME)
                .ok()
                .as_deref()
                == Some(CAPABILITIES_KEY)
            {
                let _ = delete_string_value_if_matches(
                    &registered,
                    REGISTERED_APPLICATION_NAME,
                    CAPABILITIES_KEY,
                )?;
            }
        }
        for extension in MARKDOWN_EXTENSIONS {
            let path = format!(r"Software\Classes\{extension}\OpenWithProgids");
            if let Ok(open_with) = hkcu.open_subkey_with_flags(path, KEY_READ | KEY_WRITE) {
                let _ = delete_empty_raw_value_if_matches(&open_with, PROG_ID)?;
            }
        }
        Ok(())
    }

    fn register_context_menu(executable: &str) -> Result<(), String> {
        register_context_command(TEXT_CONTEXT_KEY, "Open in Code Hangar", executable, "%1")?;
        for extension in MARKDOWN_EXTENSIONS {
            register_context_command(
                &format!(r"Software\Classes\SystemFileAssociations\{extension}\shell\CodeHangar"),
                "Open in Code Hangar",
                executable,
                "%1",
            )?;
        }
        register_context_command(
            DIRECTORY_CONTEXT_KEY,
            "Open folder in Code Hangar",
            executable,
            "%1",
        )?;
        register_context_command(
            DIRECTORY_BACKGROUND_KEY,
            "Open folder in Code Hangar",
            executable,
            "%V",
        )
    }

    fn register_context_command(
        path: &str,
        label: &str,
        executable: &str,
        placeholder: &str,
    ) -> Result<(), String> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (menu, _) = hkcu.create_subkey(path).map_err(registry_error(
            "add Open in Code Hangar to the right-click menu",
        ))?;
        menu.set_value("", &label).map_err(registry_error(
            "add Open in Code Hangar to the right-click menu",
        ))?;
        menu.set_value("Icon", &format!("\"{executable}\",0"))
            .map_err(registry_error(
                "add Open in Code Hangar to the right-click menu",
            ))?;
        let (command, _) = menu.create_subkey("command").map_err(registry_error(
            "add Open in Code Hangar to the right-click menu",
        ))?;
        command
            .set_value("", &open_command(executable, placeholder))
            .map_err(registry_error(
                "add Open in Code Hangar to the right-click menu",
            ))
    }

    fn unregister_context_menu(executable: &str) -> Result<(), String> {
        assert_shell_owner_or_vacant(executable)?;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        remove_context_command_exact(
            &hkcu,
            TEXT_CONTEXT_KEY,
            "Open in Code Hangar",
            executable,
            "%1",
        )?;
        for extension in MARKDOWN_EXTENSIONS {
            remove_context_command_exact(
                &hkcu,
                &format!(r"Software\Classes\SystemFileAssociations\{extension}\shell\CodeHangar"),
                "Open in Code Hangar",
                executable,
                "%1",
            )?;
        }
        remove_context_command_exact(
            &hkcu,
            DIRECTORY_CONTEXT_KEY,
            "Open folder in Code Hangar",
            executable,
            "%1",
        )?;
        remove_context_command_exact(
            &hkcu,
            DIRECTORY_BACKGROUND_KEY,
            "Open folder in Code Hangar",
            executable,
            "%V",
        )
    }

    fn shell_artifacts_present() -> bool {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        [
            PROG_ID_KEY,
            CAPABILITIES_KEY,
            TEXT_CONTEXT_KEY,
            DIRECTORY_CONTEXT_KEY,
            DIRECTORY_BACKGROUND_KEY,
        ]
        .into_iter()
        .any(|path| hkcu.open_subkey_with_flags(path, KEY_READ).is_ok())
            || read_string(REGISTERED_APPLICATIONS_KEY, REGISTERED_APPLICATION_NAME).is_some()
            || MARKDOWN_EXTENSIONS.into_iter().any(|extension| {
                registry_value_exists(
                    &format!(r"Software\Classes\{extension}\OpenWithProgids"),
                    PROG_ID,
                ) || RegKey::predef(HKEY_CURRENT_USER)
                    .open_subkey_with_flags(
                        format!(
                            r"Software\Classes\SystemFileAssociations\{extension}\shell\CodeHangar"
                        ),
                        KEY_READ,
                    )
                    .is_ok()
            })
    }

    fn assert_shell_owner_or_vacant(executable: &str) -> Result<(), String> {
        match read_string(PREFERENCES_KEY, "OwnerExecutable") {
            Some(owner) if same_windows_path(&owner, executable) => Ok(()),
            Some(owner) => Err(format!(
                "Another installed Code Hangar ({owner}) owns the File Explorer entries. Open that edition to change or remove them."
            )),
            None if shell_artifacts_present() => Err(
                "Existing Code Hangar File Explorer entries have no verifiable owner. They were left untouched; repair or uninstall the edition that created them first."
                    .to_string(),
            ),
            None => Ok(()),
        }
    }

    fn markdown_registration_matches(executable: &str) -> bool {
        read_string(&format!(r"{PROG_ID_KEY}\shell\open\command"), "")
            .is_some_and(|value| value == open_command(executable, "%1"))
            && read_string(REGISTERED_APPLICATIONS_KEY, REGISTERED_APPLICATION_NAME).as_deref()
                == Some(CAPABILITIES_KEY)
            && MARKDOWN_EXTENSIONS.into_iter().all(|extension| {
                read_string(&format!(r"{CAPABILITIES_KEY}\FileAssociations"), extension).as_deref()
                    == Some(PROG_ID)
                    && registry_value_exists(
                        &format!(r"Software\Classes\{extension}\OpenWithProgids"),
                        PROG_ID,
                    )
            })
    }

    fn context_registration_matches(executable: &str) -> bool {
        [
            (TEXT_CONTEXT_KEY, "%1"),
            (DIRECTORY_CONTEXT_KEY, "%1"),
            (DIRECTORY_BACKGROUND_KEY, "%V"),
        ]
        .into_iter()
        .all(|(path, placeholder)| {
            read_string(&format!(r"{path}\command"), "")
                .is_some_and(|value| value == open_command(executable, placeholder))
        }) && MARKDOWN_EXTENSIONS.into_iter().all(|extension| {
            read_string(
                &format!(
                    r"Software\Classes\SystemFileAssociations\{extension}\shell\CodeHangar\command"
                ),
                "",
            )
            .is_some_and(|value| value == open_command(executable, "%1"))
        })
    }

    fn current_executable() -> Result<String, String> {
        let path = std::env::current_exe().map_err(|err| {
            format!("Code Hangar can't find its own program file ({err}). Reinstall Code Hangar.")
        })?;
        Ok(display_windows_path(&path))
    }

    fn display_windows_path(path: &Path) -> String {
        let value = path.to_string_lossy();
        value.strip_prefix(r"\\?\").unwrap_or(&value).to_string()
    }

    fn same_windows_path(left: &str, right: &str) -> bool {
        let normalize =
            |value: &str| display_windows_path(&PathBuf::from(value)).replace('/', "\\");
        let left = normalize(left);
        let right = normalize(right);
        if left == right {
            return true;
        }
        let Ok(left_identity) = hangar_fs::validate_local_content_path(Path::new(&left)) else {
            return false;
        };
        let Ok(right_identity) = hangar_fs::validate_local_content_path(Path::new(&right)) else {
            return false;
        };
        !left_identity.inaccessible
            && !right_identity.inaccessible
            && left_identity.volume_id.is_some()
            && left_identity.volume_id == right_identity.volume_id
            && left_identity.inode_key.is_some()
            && left_identity.inode_key == right_identity.inode_key
    }

    fn open_command(executable: &str, placeholder: &str) -> String {
        format!("\"{executable}\" \"{placeholder}\"")
    }

    fn background_run_command(executable: &str) -> String {
        format!("\"{executable}\" --background")
    }

    fn background_run_owner(command: &str) -> Option<&str> {
        command
            .strip_suffix(" --background")?
            .strip_prefix('"')?
            .strip_suffix('"')
            .filter(|value| !value.is_empty())
    }

    fn read_string(path: &str, name: &str) -> Option<String> {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(path, KEY_READ)
            .ok()?
            .get_value(name)
            .ok()
    }

    fn read_dword(path: &str, name: &str) -> Option<u32> {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(path, KEY_READ)
            .ok()?
            .get_value(name)
            .ok()
    }

    fn registry_value_exists(path: &str, name: &str) -> bool {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(path, KEY_READ)
            .ok()
            .and_then(|key| key.get_raw_value(name).ok())
            .is_some()
    }

    fn remove_markdown_prog_id_exact(hkcu: &RegKey, executable: &str) -> Result<(), String> {
        let command_path = format!(r"{PROG_ID_KEY}\shell\open\command");
        if let Ok(command) = hkcu.open_subkey_with_flags(&command_path, KEY_READ | KEY_WRITE) {
            let _ = delete_string_value_if_matches(&command, "", &open_command(executable, "%1"))?;
        }
        delete_key_if_empty(hkcu, &command_path)?;
        delete_key_if_empty(hkcu, &format!(r"{PROG_ID_KEY}\shell\open"))?;
        delete_key_if_empty(hkcu, &format!(r"{PROG_ID_KEY}\shell"))?;

        let icon_path = format!(r"{PROG_ID_KEY}\DefaultIcon");
        if let Ok(icon) = hkcu.open_subkey_with_flags(&icon_path, KEY_READ | KEY_WRITE) {
            let _ = delete_string_value_if_matches(&icon, "", &format!("\"{executable}\",0"))?;
        }
        delete_key_if_empty(hkcu, &icon_path)?;
        if let Ok(prog_id) = hkcu.open_subkey_with_flags(PROG_ID_KEY, KEY_READ | KEY_WRITE) {
            let _ = delete_string_value_if_matches(&prog_id, "", "Markdown document")?;
            let _ =
                delete_string_value_if_matches(&prog_id, "FriendlyTypeName", "Markdown document")?;
        }
        delete_key_if_empty(hkcu, PROG_ID_KEY)
    }

    fn remove_capabilities_exact(hkcu: &RegKey) -> Result<(), String> {
        let associations_path = format!(r"{CAPABILITIES_KEY}\FileAssociations");
        if let Ok(associations) =
            hkcu.open_subkey_with_flags(&associations_path, KEY_READ | KEY_WRITE)
        {
            for extension in MARKDOWN_EXTENSIONS {
                let _ = delete_string_value_if_matches(&associations, extension, PROG_ID)?;
            }
        }
        delete_key_if_empty(hkcu, &associations_path)?;
        if let Ok(capabilities) =
            hkcu.open_subkey_with_flags(CAPABILITIES_KEY, KEY_READ | KEY_WRITE)
        {
            let _ =
                delete_string_value_if_matches(&capabilities, "ApplicationName", "Code Hangar")?;
            let _ = delete_string_value_if_matches(
                &capabilities,
                "ApplicationDescription",
                "Find, read and safely clean up your AI coding projects",
            )?;
        }
        delete_key_if_empty(hkcu, CAPABILITIES_KEY)
    }

    fn remove_context_command_exact(
        hkcu: &RegKey,
        path: &str,
        label: &str,
        executable: &str,
        placeholder: &str,
    ) -> Result<(), String> {
        let command_path = format!(r"{path}\command");
        if let Ok(command) = hkcu.open_subkey_with_flags(&command_path, KEY_READ | KEY_WRITE) {
            let _ = delete_string_value_if_matches(
                &command,
                "",
                &open_command(executable, placeholder),
            )?;
        }
        delete_key_if_empty(hkcu, &command_path)?;
        if let Ok(menu) = hkcu.open_subkey_with_flags(path, KEY_READ | KEY_WRITE) {
            let _ = delete_string_value_if_matches(&menu, "Icon", &format!("\"{executable}\",0"))?;
            let _ = delete_string_value_if_matches(&menu, "", label)?;
        }
        delete_key_if_empty(hkcu, path)
    }

    /// Remove only a key with no remaining values or children. This preserves
    /// additions from another program instead of recursively deleting them.
    fn delete_key_if_empty(parent: &RegKey, path: &str) -> Result<(), String> {
        let key = match parent.open_subkey_with_flags(path, KEY_READ) {
            Ok(key) => key,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => {
                return Err(format!(
                    "Windows didn't let Code Hangar inspect one of its settings ({error})."
                ))
            }
        };
        if key.enum_values().next().is_some() || key.enum_keys().next().is_some() {
            return Ok(());
        }
        drop(key);
        match parent.delete_subkey(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!(
                "Windows didn't let Code Hangar remove one of its settings ({error})."
            )),
        }
    }

    fn delete_string_value_if_matches(
        key: &RegKey,
        name: &str,
        expected: &str,
    ) -> Result<bool, String> {
        if key.get_value::<String, _>(name).ok().as_deref() != Some(expected)
            || key.get_value::<String, _>(name).ok().as_deref() != Some(expected)
        {
            return Ok(false);
        }
        delete_value_if_present(key, name)?;
        Ok(true)
    }

    fn delete_empty_raw_value_if_matches(key: &RegKey, name: &str) -> Result<bool, String> {
        let matches = || {
            key.get_raw_value(name)
                .ok()
                .is_some_and(|value| value.vtype == REG_NONE && value.bytes.is_empty())
        };
        if !matches() || !matches() {
            return Ok(false);
        }
        delete_value_if_present(key, name)?;
        Ok(true)
    }

    fn delete_value_if_present(key: &RegKey, name: &str) -> Result<(), String> {
        match key.delete_value(name) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!(
                "Windows didn't let Code Hangar remove one of its settings ({error})."
            )),
        }
    }

    fn registry_error(action: &'static str) -> impl FnOnce(io::Error) -> String {
        move |error| format!("Windows didn't let Code Hangar {action} ({error}).")
    }

    fn notify_shell() {
        // SAFETY: SHCNE_ASSOCCHANGED with SHCNF_IDLIST requires two null item
        // pointers. This asks Explorer to refresh association caches only.
        unsafe {
            SHChangeNotify(
                SHCNE_ASSOCCHANGED as i32,
                SHCNF_IDLIST,
                std::ptr::null(),
                std::ptr::null(),
            );
        }
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_test_never_opens_a_windows_settings_or_properties_window() {
            for refused in [open_default_apps(), open_recycle_bin_properties()] {
                assert!(refused
                    .unwrap_err()
                    .contains("A test reached a real Windows question"));
            }
        }

        #[test]
        fn commands_quote_both_executable_and_shell_placeholder() {
            assert_eq!(
                open_command(r"C:\Program Files\Code Hangar\Code Hangar.exe", "%1"),
                r#""C:\Program Files\Code Hangar\Code Hangar.exe" "%1""#
            );
            assert_eq!(
                background_run_command(r"C:\Program Files\Code Hangar\Code Hangar.exe"),
                r#""C:\Program Files\Code Hangar\Code Hangar.exe" --background"#
            );
        }

        #[test]
        fn ownership_comparison_uses_native_identity_for_existing_executables() {
            let root = tempfile::tempdir().unwrap();
            let executable = root.path().join("Code Hangar.exe");
            std::fs::write(&executable, b"test executable").unwrap();
            let ordinary = executable.to_string_lossy().into_owned();
            let extended = format!(r"\\?\{ordinary}");
            assert!(same_windows_path(&ordinary, &extended));
            assert!(!same_windows_path(
                r"C:\definitely-missing\Code Hangar.exe",
                r"c:\definitely-missing\code hangar.exe"
            ));
        }

        #[test]
        fn case_distinct_ntfs_executables_are_different_shell_owners() {
            let root = tempfile::tempdir().unwrap();
            let parent = root.path().join("case-owner");
            std::fs::create_dir(&parent).unwrap();
            let enabled = std::process::Command::new("fsutil.exe")
                .args(["file", "setCaseSensitiveInfo"])
                .arg(&parent)
                .arg("enable")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|status| status.success());
            if !enabled {
                eprintln!("skipped: this PC cannot make a case-sensitive test folder");
                return;
            }
            let upper = parent.join("Foo");
            let lower = parent.join("foo");
            std::fs::create_dir(&upper).unwrap();
            std::fs::create_dir(&lower).unwrap();
            let upper_exe = upper.join("code-hangar.exe");
            let lower_exe = lower.join("code-hangar.exe");
            std::fs::write(&upper_exe, b"upper").unwrap();
            std::fs::write(&lower_exe, b"lower").unwrap();
            assert!(!same_windows_path(
                &upper_exe.to_string_lossy(),
                &lower_exe.to_string_lossy()
            ));
        }

        #[test]
        fn startup_owner_is_parsed_only_from_the_exact_registered_shape() {
            assert_eq!(
                background_run_owner(
                    r#""C:\Program Files\Code Hangar\Code Hangar.exe" --background"#
                ),
                Some(r"C:\Program Files\Code Hangar\Code Hangar.exe")
            );
            assert_eq!(
                background_run_owner(r"C:\CodeHangar.exe --background"),
                None
            );
            assert_eq!(background_run_owner(r#""C:\CodeHangar.exe" --other"#), None);
        }

        #[test]
        fn named_shell_mutex_excludes_another_thread() {
            use std::sync::mpsc;
            use std::time::Duration;

            let first = ShellMutationMutex::acquire().unwrap();
            let (started_tx, started_rx) = mpsc::channel();
            let (acquired_tx, acquired_rx) = mpsc::channel();
            let waiter = std::thread::spawn(move || {
                started_tx.send(()).unwrap();
                let _second = ShellMutationMutex::acquire().unwrap();
                acquired_tx.send(()).unwrap();
            });
            started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            assert!(acquired_rx
                .recv_timeout(Duration::from_millis(100))
                .is_err());
            drop(first);
            acquired_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            waiter.join().unwrap();
        }
    }
}

#[cfg(windows)]
pub use platform::{
    dismiss_default_guide, open_default_apps, open_recycle_bin_properties, set, set_run_at_login,
    status,
};

#[cfg(not(windows))]
pub fn status() -> Result<ShellIntegrationStatus, String> {
    Ok(ShellIntegrationStatus {
        background_refresh_enabled: true,
        close_to_tray: true,
        ..ShellIntegrationStatus::default()
    })
}

#[cfg(not(windows))]
pub fn set(_markdown: bool, _context_menu: bool) -> Result<ShellIntegrationStatus, String> {
    Err("File Explorer options are only available on Windows.".to_string())
}

#[cfg(not(windows))]
pub fn set_run_at_login(_enabled: bool) -> Result<ShellIntegrationStatus, String> {
    Err("Start with Windows is only available on Windows.".to_string())
}

#[cfg(not(windows))]
pub fn dismiss_default_guide() -> Result<ShellIntegrationStatus, String> {
    status()
}

#[cfg(not(windows))]
pub fn open_recycle_bin_properties() -> Result<(), String> {
    Err("The Recycle Bin's properties are only available on Windows.".to_string())
}

#[cfg(not(windows))]
pub fn open_default_apps() -> Result<(), String> {
    Err("Default Apps settings are only available on Windows.".to_string())
}
