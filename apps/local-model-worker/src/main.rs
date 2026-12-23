//! Private stdio worker. The host supplies one validated model and bounded evidence.
use hangar_intelligence::{
    onnx::Gliclass, packs, DecisionBackend, EvidenceBundle, MAX_CONTEXT_BYTES,
};
use std::{
    io::{self, BufRead, Write},
    path::Path,
    sync::atomic::AtomicBool,
};

fn main() {
    if run().is_err() {
        std::process::exit(1);
    }
}
fn run() -> Result<(), String> {
    let _limits = limit_process()?;
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 4 {
        return Err("Invalid worker invocation.".into());
    }
    let manifest = packs::catalog()
        .into_iter()
        .find(|m| m.profile == args[1])
        .ok_or("Unknown profile")?;
    let mut model = Gliclass::load(Path::new(&args[2]), Path::new(&args[3]), manifest)?;
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "{{\"state\":\"ready\"}}").map_err(|e| e.to_string())?;
    stdout.flush().map_err(|e| e.to_string())?;
    let stdin = io::stdin();
    let mut input = stdin.lock();
    loop {
        let mut line = Vec::new();
        // BufRead::read_line alone permits unbounded allocation from malformed input.
        let count = io::Read::take(&mut input, MAX_CONTEXT_BYTES as u64 + 2)
            .read_until(b'\n', &mut line)
            .map_err(|e| e.to_string())?;
        if count == 0 {
            return Ok(());
        }
        if count > MAX_CONTEXT_BYTES + 1 || !line.ends_with(b"\n") {
            return Err("Oversized worker request.".into());
        }
        let evidence: EvidenceBundle = serde_json::from_slice(&line).map_err(|e| e.to_string())?;
        let output = model.evaluate(&evidence, &AtomicBool::new(false));
        // Errors never echo evidence or local paths to the frontend/log.
        let response = match output {
            Ok(value) => serde_json::to_value(value).map_err(|e| e.to_string())?,
            Err(_) => serde_json::json!({"error":"Local model could not interpret this evidence."}),
        };
        writeln!(stdout, "{response}").map_err(|e| e.to_string())?;
        stdout.flush().map_err(|e| e.to_string())?;
    }
}

#[cfg(windows)]
struct ProcessLimits(windows_sys::Win32::Foundation::HANDLE);
#[cfg(windows)]
impl Drop for ProcessLimits {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}
#[cfg(windows)]
fn limit_process() -> Result<ProcessLimits, String> {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::{
            JobObjects::*,
            LibraryLoader::{
                SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32,
                LOAD_LIBRARY_SEARCH_USER_DIRS,
            },
            Threading::GetCurrentProcess,
        },
    };
    unsafe {
        // Never search the current working directory/PATH for runtime dependencies.
        if SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_USER_DIRS)
            == 0
        {
            return Err("Cannot restrict DLL loading.".into());
        }
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return Err("Cannot create model resource limits.".into());
        }
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_ACTIVE_PROCESS | JOB_OBJECT_LIMIT_PROCESS_MEMORY;
        limits.BasicLimitInformation.ActiveProcessLimit = 1;
        limits.ProcessMemoryLimit = 3 * 1024 * 1024 * 1024;
        if SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &limits as *const _ as *const _,
            std::mem::size_of_val(&limits) as u32,
        ) == 0
            || AssignProcessToJobObject(job, GetCurrentProcess()) == 0
        {
            CloseHandle(job);
            return Err("Cannot establish model resource limits.".into());
        }
        Ok(ProcessLimits(job))
    }
}
#[cfg(not(windows))]
fn limit_process() -> Result<(), String> {
    Err("This worker is qualified only for Windows x64.".into())
}
