use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_IO_PENDING, ERROR_MORE_DATA, ERROR_PIPE_CONNECTED,
    GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
    TOKEN_USER,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED,
    OPEN_EXISTING, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, SYNCHRONIZE,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
    GetNamedPipeServerProcessId, SetNamedPipeHandleState, WaitNamedPipeW, PIPE_READMODE_MESSAGE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_MESSAGE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentProcessId, GetProcessId, GetProcessTimes, OpenProcess,
    OpenProcessToken, QueryFullProcessImageNameW, WaitForSingleObject,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

use super::{
    AgentRequest, AgentResponse, LocalAgentTransportError, LocalProcessIdentity, RequestHandler,
    SensitiveBytes, MAX_LIVE_PIPE_CLIENTS, MAX_REQUEST_BYTES, MAX_RESPONSE_BYTES, PROTOCOL_VERSION,
};

const PIPE_PREFIX: &str = r"\\.\pipe\codehangar-";
const MIN_ENDPOINT_ID_BYTES: usize = 16;
const MAX_ENDPOINT_ID_BYTES: usize = 128;
const DEFAULT_IO_TIMEOUT_MS: u32 = 15_000;
const MAX_IO_TIMEOUT_MS: u32 = 120_000;
const MIN_IO_TIMEOUT_MS: u32 = 100;
// Internal named-pipe framing acknowledgement. It is deliberately outside the
// JSON agent protocol: both endpoints link this transport crate, and an older
// client that closes after reading the response remains safe. The server waits
// only for the existing bounded I/O deadline, so a client cannot retain a slot
// indefinitely after application dispatch.
const RESPONSE_CONSUMED_ACK: &[u8] = b"codehangar-response-consumed/1";

#[derive(Debug)]
struct OwnedHandle(HANDLE);

// Windows kernel handles can be transferred between threads. This wrapper owns
// the handle and closes it exactly once.
unsafe impl Send for OwnedHandle {}

impl OwnedHandle {
    fn new(handle: HANDLE, label: &str) -> Result<Self, LocalAgentTransportError> {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            Err(io_error(label))
        } else {
            Ok(Self(handle))
        }
    }

    fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            unsafe { CloseHandle(self.0) };
        }
    }
}

struct LocalAllocation(*mut core::ffi::c_void);

impl Drop for LocalAllocation {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { LocalFree(self.0) };
        }
    }
}

struct VerifiedProcess {
    identity: LocalProcessIdentity,
    // Keep the exact process object alive through the exchange. This closes the
    // PID-reuse window after the creation-time check.
    _process: OwnedHandle,
}

/// A local-only broker. The first pipe instance and its protected DACL are
/// created synchronously, so startup cannot publish a dead or squatted endpoint.
pub struct LocalAgentServer {
    endpoint: String,
    process_identity: LocalProcessIdentity,
}

impl LocalAgentServer {
    pub fn start(endpoint_id: &str, handler: RequestHandler) -> Result<Self, String> {
        Self::start_with_timeout(endpoint_id, handler, DEFAULT_IO_TIMEOUT_MS)
            .map_err(|error| error.to_string())
    }

    fn start_with_timeout(
        endpoint_id: &str,
        handler: RequestHandler,
        io_timeout_ms: u32,
    ) -> Result<Self, LocalAgentTransportError> {
        let endpoint = endpoint_from_id(endpoint_id)?;
        validate_timeout(io_timeout_ms)?;
        let process_identity = current_process_identity()?;
        let first_pipe = create_pipe_instance(&endpoint, true, io_timeout_ms)?;
        let thread_endpoint = endpoint.clone();
        let thread_identity = process_identity.clone();
        std::thread::Builder::new()
            .name("codehangar-local-agent".to_string())
            .spawn(move || {
                serve_named_pipe(
                    thread_endpoint,
                    handler,
                    first_pipe,
                    thread_identity,
                    io_timeout_ms,
                )
            })
            .map_err(|error| {
                LocalAgentTransportError::Io(format!(
                    "Code Hangar couldn't start the connection for other AI tools: {error}"
                ))
            })?;
        Ok(Self {
            endpoint,
            process_identity,
        })
    }

    #[cfg(test)]
    pub(crate) fn start_for_test(
        endpoint_id: &str,
        handler: RequestHandler,
        timeout: Duration,
    ) -> Result<Self, LocalAgentTransportError> {
        Self::start_with_timeout(endpoint_id, handler, duration_millis(timeout)?)
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    pub fn process_identity(&self) -> &LocalProcessIdentity {
        &self.process_identity
    }
}

/// Reusable one-request-per-connection client. A verified server claim is
/// mandatory: callers must obtain it from the private session descriptor before
/// loading the access token. `call` checks the live process before serializing or
/// writing that token.
pub struct LocalAgentClient {
    endpoint: String,
    expected_server: LocalProcessIdentity,
    current_process: LocalProcessIdentity,
    io_timeout_ms: u32,
    answer_timeout_ms: u32,
}

impl LocalAgentClient {
    pub fn new(
        endpoint: impl Into<String>,
        expected_server: LocalProcessIdentity,
    ) -> Result<Self, LocalAgentTransportError> {
        let endpoint = endpoint.into();
        validate_endpoint(&endpoint)?;
        validate_identity_claim(&expected_server)?;
        let current_process = current_process_identity()?;
        if current_process.session_id != expected_server.session_id
            || current_process.user_sid != expected_server.user_sid
        {
            return Err(LocalAgentTransportError::Identity(
                "The broker descriptor is not for this Windows user and session.".to_string(),
            ));
        }
        Ok(Self {
            endpoint,
            expected_server,
            current_process,
            io_timeout_ms: DEFAULT_IO_TIMEOUT_MS,
            answer_timeout_ms: DEFAULT_IO_TIMEOUT_MS,
        })
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Result<Self, LocalAgentTransportError> {
        self.io_timeout_ms = duration_millis(timeout)?;
        self.answer_timeout_ms = self.io_timeout_ms;
        Ok(self)
    }

    /// How long to wait for the answer once the request is in, when that is longer than
    /// reaching the server may take.
    pub fn with_answer_timeout(
        mut self,
        timeout: Duration,
    ) -> Result<Self, LocalAgentTransportError> {
        self.answer_timeout_ms = duration_millis(timeout)?;
        Ok(self)
    }

    pub fn expected_server(&self) -> &LocalProcessIdentity {
        &self.expected_server
    }

    pub fn call(&self, request: &AgentRequest) -> Result<AgentResponse, LocalAgentTransportError> {
        request
            .validate_wire()
            .map_err(LocalAgentTransportError::InvalidInput)?;
        if request.protocol != PROTOCOL_VERSION {
            return Err(LocalAgentTransportError::Protocol(format!(
                "Unsupported protocol. Expected {PROTOCOL_VERSION}."
            )));
        }

        // Establish and validate the pipe/process binding before serializing the
        // request. In particular, no access token is copied into a wire buffer
        // until this proof succeeds.
        let pipe = open_pipe_client(&self.endpoint, self.io_timeout_ms)?;
        let _server_process = self.verify_live_server(pipe.raw())?;

        let encoded = serde_json::to_vec(request).map_err(|error| {
            LocalAgentTransportError::InvalidInput(format!(
                "The request could not be encoded: {error}"
            ))
        })?;
        if encoded.is_empty() || encoded.len() > MAX_REQUEST_BYTES {
            return Err(LocalAgentTransportError::InvalidInput(
                "The encoded request exceeds the transport limit.".to_string(),
            ));
        }
        let encoded = SensitiveBytes::from_vec(encoded);
        overlapped_write(
            pipe.raw(),
            encoded.as_slice(),
            MAX_REQUEST_BYTES,
            self.io_timeout_ms,
            "request write",
        )?;
        // This copy holds the access token, and the answer can take a while.
        drop(encoded);

        let response_bytes = overlapped_read_message(
            pipe.raw(),
            MAX_RESPONSE_BYTES,
            self.answer_timeout_ms,
            "response read",
        )?;
        let response: AgentResponse =
            serde_json::from_slice(response_bytes.as_slice()).map_err(|error| {
                LocalAgentTransportError::Protocol(format!(
                    "The broker returned invalid response JSON: {error}"
                ))
            })?;
        drop(response_bytes);
        response
            .validate_wire()
            .map_err(LocalAgentTransportError::Protocol)?;
        if response.request_id != request.request_id {
            return Err(LocalAgentTransportError::Protocol(
                "The response request ID does not match the request.".to_string(),
            ));
        }
        // `DisconnectNamedPipe` discards response bytes the client has not read.
        // Tell a current server that the complete, validated response is now in
        // this process before it disconnects. The acknowledgement is best effort
        // after validation so a current client remains compatible with an older
        // server that already closed the instance after its write completed.
        let _ = overlapped_write(
            pipe.raw(),
            RESPONSE_CONSUMED_ACK,
            RESPONSE_CONSUMED_ACK.len(),
            self.io_timeout_ms,
            "response acknowledgement",
        );
        Ok(response)
    }

    fn verify_live_server(
        &self,
        pipe: HANDLE,
    ) -> Result<VerifiedProcess, LocalAgentTransportError> {
        let mut server_pid = 0_u32;
        if unsafe { GetNamedPipeServerProcessId(pipe, &mut server_pid) } == 0 || server_pid == 0 {
            return Err(identity_io_error(
                "The named-pipe server process could not be identified",
            ));
        }
        let server = inspect_process(server_pid)?;
        if server.identity.user_sid != self.current_process.user_sid
            || server.identity.session_id != self.current_process.session_id
        {
            return Err(LocalAgentTransportError::Identity(
                "The named-pipe server is not in this Windows user and session.".to_string(),
            ));
        }
        if server.identity != self.expected_server {
            return Err(LocalAgentTransportError::Identity(
                "The live named-pipe server does not match the verified session descriptor."
                    .to_string(),
            ));
        }
        Ok(server)
    }
}

/// Capture the current broker/client process identity for a private descriptor.
pub fn current_process_identity() -> Result<LocalProcessIdentity, LocalAgentTransportError> {
    Ok(inspect_process(unsafe { GetCurrentProcessId() })?.identity)
}

struct PipeClientSlot(Arc<AtomicUsize>);

impl Drop for PipeClientSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn serve_named_pipe(
    endpoint: String,
    handler: RequestHandler,
    mut listening_pipe: OwnedHandle,
    server_identity: LocalProcessIdentity,
    io_timeout_ms: u32,
) {
    let live_clients = Arc::new(AtomicUsize::new(0));
    loop {
        if connect_pipe(listening_pipe.raw(), io_timeout_ms).is_err() {
            match create_pipe_instance(&endpoint, false, io_timeout_ms) {
                Ok(replacement) => {
                    listening_pipe = replacement;
                    continue;
                }
                Err(_) => return,
            }
        }

        // Create the next listener while this connected instance still owns the
        // name. This avoids an unowned gap between accepted connections.
        let next_pipe = create_pipe_instance(&endpoint, false, io_timeout_ms);
        let connected_pipe = listening_pipe;

        if live_clients.fetch_add(1, Ordering::SeqCst) >= MAX_LIVE_PIPE_CLIENTS {
            live_clients.fetch_sub(1, Ordering::SeqCst);
            unsafe { DisconnectNamedPipe(connected_pipe.raw()) };
            drop(connected_pipe);
        } else {
            let slot = PipeClientSlot(Arc::clone(&live_clients));
            let client_handler = Arc::clone(&handler);
            let client_identity = server_identity.clone();
            let spawn = std::thread::Builder::new()
                .name("codehangar-local-agent-client".to_string())
                .spawn(move || {
                    let _slot = slot;
                    handle_pipe_client(
                        connected_pipe.raw(),
                        &client_handler,
                        &client_identity,
                        io_timeout_ms,
                    );
                    unsafe { DisconnectNamedPipe(connected_pipe.raw()) };
                });
            if spawn.is_err() {
                // The closure (including its slot and handle) was dropped by
                // `spawn`, so no separate decrement or CloseHandle is needed.
            }
        }

        match next_pipe {
            Ok(next) => listening_pipe = next,
            Err(_) => return,
        }
    }
}

fn handle_pipe_client(
    pipe: HANDLE,
    handler: &RequestHandler,
    server_identity: &LocalProcessIdentity,
    io_timeout_ms: u32,
) {
    // Reject unprovable or cross-user/session peers before allocating the large
    // request buffer or reading credentials.
    let _client_process = match verify_pipe_client(pipe, server_identity) {
        Ok(process) => process,
        Err(_) => return,
    };

    let request_bytes =
        match overlapped_read_message(pipe, MAX_REQUEST_BYTES, io_timeout_ms, "request read") {
            Ok(bytes) => bytes,
            Err(error) => {
                let response = AgentResponse::failure("unknown", bounded_error(&error.to_string()));
                let _ = write_response_and_wait_for_consumption(pipe, &response, io_timeout_ms);
                return;
            }
        };
    let request = serde_json::from_slice::<AgentRequest>(request_bytes.as_slice());
    // Clear the raw JSON copy of the token before invoking application code.
    drop(request_bytes);

    let (request_id, response) = match request {
        Ok(request) => {
            let request_id = request.request_id.clone();
            // Dropping `request` on any early return (wire-validation or
            // protocol mismatch) wipes `request.token` via `AgentRequest::drop`.
            let response = match request.validate_wire() {
                Err(error) => AgentResponse::failure(request_id.clone(), error),
                Ok(()) if request.protocol != PROTOCOL_VERSION => AgentResponse::failure(
                    request_id.clone(),
                    format!("Unsupported protocol. Expected {PROTOCOL_VERSION}."),
                ),
                Ok(()) => handler(request),
            };
            (request_id, response)
        }
        Err(error) => (
            "unknown".to_string(),
            AgentResponse::failure("unknown", format!("Invalid request JSON: {error}")),
        ),
    };

    let response = match response.validate_wire() {
        Ok(()) if response.request_id == request_id => response,
        Ok(()) => AgentResponse::failure(
            request_id,
            "The request handler returned a mismatched request ID.",
        ),
        Err(error) => AgentResponse::failure(request_id, bounded_error(&error)),
    };
    let _ = write_response_and_wait_for_consumption(pipe, &response, io_timeout_ms);
}

fn write_response_and_wait_for_consumption(
    pipe: HANDLE,
    response: &AgentResponse,
    io_timeout_ms: u32,
) -> Result<(), LocalAgentTransportError> {
    write_response(pipe, response, io_timeout_ms)?;
    let acknowledgement = overlapped_read_message(
        pipe,
        RESPONSE_CONSUMED_ACK.len(),
        io_timeout_ms,
        "response acknowledgement",
    )?;
    validate_response_consumed_ack(acknowledgement.as_slice())
}

fn validate_response_consumed_ack(bytes: &[u8]) -> Result<(), LocalAgentTransportError> {
    if bytes == RESPONSE_CONSUMED_ACK {
        Ok(())
    } else {
        Err(LocalAgentTransportError::Protocol(
            "The response acknowledgement was not valid.".to_string(),
        ))
    }
}

fn write_response(
    pipe: HANDLE,
    response: &AgentResponse,
    io_timeout_ms: u32,
) -> Result<(), LocalAgentTransportError> {
    let mut encoded = serde_json::to_vec(response).map_err(|error| {
        LocalAgentTransportError::Protocol(format!("The response could not be encoded: {error}"))
    })?;
    if encoded.len() > MAX_RESPONSE_BYTES {
        encoded = serde_json::to_vec(&AgentResponse::failure(
            response.request_id.clone(),
            "The response exceeded the transport limit.",
        ))
        .map_err(|error| {
            LocalAgentTransportError::Protocol(format!(
                "The bounded response could not be encoded: {error}"
            ))
        })?;
    }
    let encoded = SensitiveBytes::from_vec(encoded);
    overlapped_write(
        pipe,
        encoded.as_slice(),
        MAX_RESPONSE_BYTES,
        io_timeout_ms,
        "response write",
    )
}

fn endpoint_from_id(endpoint_id: &str) -> Result<String, LocalAgentTransportError> {
    if endpoint_id.len() < MIN_ENDPOINT_ID_BYTES
        || endpoint_id.len() > MAX_ENDPOINT_ID_BYTES
        || !endpoint_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err(LocalAgentTransportError::InvalidInput(
            "The connection address for other AI tools isn't valid.".to_string(),
        ));
    }
    Ok(format!("{PIPE_PREFIX}{endpoint_id}"))
}

fn validate_endpoint(endpoint: &str) -> Result<(), LocalAgentTransportError> {
    let endpoint_id = endpoint.strip_prefix(PIPE_PREFIX).ok_or_else(|| {
        LocalAgentTransportError::InvalidInput(
            "The broker endpoint is not a Code Hangar local pipe.".to_string(),
        )
    })?;
    if endpoint_from_id(endpoint_id)? != endpoint {
        return Err(LocalAgentTransportError::InvalidInput(
            "The broker endpoint has invalid characters.".to_string(),
        ));
    }
    Ok(())
}

fn validate_identity_claim(
    identity: &LocalProcessIdentity,
) -> Result<(), LocalAgentTransportError> {
    if identity.pid == 0 || identity.started_100ns == 0 {
        return Err(LocalAgentTransportError::InvalidInput(
            "The broker identity has a zero PID or process start time.".to_string(),
        ));
    }
    if identity.user_sid.is_empty()
        || identity.user_sid.len() > 184
        || !identity.user_sid.starts_with("S-")
        || identity.user_sid.chars().any(char::is_control)
    {
        return Err(LocalAgentTransportError::InvalidInput(
            "The broker identity has an invalid user SID.".to_string(),
        ));
    }
    if identity.image_path.is_empty()
        || identity.image_path.encode_utf16().count() >= 32_768
        || identity
            .image_path
            .chars()
            .any(|character| character == '\0')
    {
        return Err(LocalAgentTransportError::InvalidInput(
            "The broker identity has an invalid image path.".to_string(),
        ));
    }
    Ok(())
}

fn validate_timeout(timeout_ms: u32) -> Result<(), LocalAgentTransportError> {
    if !(MIN_IO_TIMEOUT_MS..=MAX_IO_TIMEOUT_MS).contains(&timeout_ms) {
        return Err(LocalAgentTransportError::InvalidInput(format!(
            "The transport timeout must be between {MIN_IO_TIMEOUT_MS} and {MAX_IO_TIMEOUT_MS} milliseconds."
        )));
    }
    Ok(())
}

fn duration_millis(timeout: Duration) -> Result<u32, LocalAgentTransportError> {
    let milliseconds = u32::try_from(timeout.as_millis()).map_err(|_| {
        LocalAgentTransportError::InvalidInput("The transport timeout is too large.".to_string())
    })?;
    validate_timeout(milliseconds)?;
    Ok(milliseconds)
}

fn create_pipe_instance(
    endpoint: &str,
    first_instance: bool,
    io_timeout_ms: u32,
) -> Result<OwnedHandle, LocalAgentTransportError> {
    let sid = current_user_sid()?;
    // Protected DACL: only LocalSystem and the current user can connect. Local
    // Administrators are intentionally absent from the pipe ACL.
    let sddl = format!("D:P(A;;GA;;;SY)(A;;GA;;;{sid})");
    let sddl_wide = wide(&sddl);
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl_wide.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            std::ptr::null_mut(),
        )
    } == 0
        || descriptor.is_null()
    {
        return Err(io_error(
            "The local pipe security descriptor could not be built",
        ));
    }
    let _descriptor = LocalAllocation(descriptor);
    let security = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    let mut access = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
    if first_instance {
        access |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    let endpoint = wide(endpoint);
    let pipe = unsafe {
        CreateNamedPipeW(
            endpoint.as_ptr(),
            access,
            PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            MAX_RESPONSE_BYTES as u32,
            MAX_REQUEST_BYTES as u32,
            io_timeout_ms,
            &security,
        )
    };
    OwnedHandle::new(pipe, "The protected local pipe could not be created")
}

fn connect_pipe(pipe: HANDLE, timeout_ms: u32) -> Result<(), LocalAgentTransportError> {
    let event = OwnedHandle::new(
        unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) },
        "The pipe connect event could not be created",
    )?;
    let mut overlapped = OVERLAPPED {
        hEvent: event.raw(),
        ..Default::default()
    };
    if unsafe { ConnectNamedPipe(pipe, &mut overlapped) } != 0 {
        return Ok(());
    }
    match unsafe { GetLastError() } {
        ERROR_PIPE_CONNECTED => Ok(()),
        ERROR_IO_PENDING => {
            wait_overlapped(
                pipe,
                &mut overlapped,
                event.raw(),
                &mut 0_u32,
                timeout_ms,
                "pipe connection",
            )?;
            Ok(())
        }
        _ => Err(io_error("The local pipe could not accept a connection")),
    }
}

fn open_pipe_client(
    endpoint: &str,
    timeout_ms: u32,
) -> Result<OwnedHandle, LocalAgentTransportError> {
    validate_endpoint(endpoint)?;
    let endpoint = wide(endpoint);
    if unsafe { WaitNamedPipeW(endpoint.as_ptr(), timeout_ms) } == 0 {
        return Err(LocalAgentTransportError::Unavailable(format!(
            "The Code Hangar broker is unavailable: {}",
            std::io::Error::last_os_error()
        )));
    }
    let pipe = unsafe {
        CreateFileW(
            endpoint.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            0,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
            std::ptr::null_mut(),
        )
    };
    let pipe = OwnedHandle::new(pipe, "The Code Hangar broker pipe could not be opened")?;
    let mode = PIPE_READMODE_MESSAGE;
    if unsafe { SetNamedPipeHandleState(pipe.raw(), &mode, std::ptr::null(), std::ptr::null()) }
        == 0
    {
        return Err(io_error(
            "The Code Hangar broker pipe could not enter message mode",
        ));
    }
    Ok(pipe)
}

fn verify_pipe_client(
    pipe: HANDLE,
    server_identity: &LocalProcessIdentity,
) -> Result<VerifiedProcess, LocalAgentTransportError> {
    let mut client_pid = 0_u32;
    if unsafe { GetNamedPipeClientProcessId(pipe, &mut client_pid) } == 0 || client_pid == 0 {
        return Err(identity_io_error(
            "The named-pipe client process could not be identified",
        ));
    }
    let client = inspect_process(client_pid)?;
    if client.identity.session_id != server_identity.session_id
        || client.identity.user_sid != server_identity.user_sid
    {
        return Err(LocalAgentTransportError::Identity(
            "The named-pipe client is not in the broker's Windows user and session.".to_string(),
        ));
    }
    Ok(client)
}

fn inspect_process(pid: u32) -> Result<VerifiedProcess, LocalAgentTransportError> {
    if pid == 0 {
        return Err(LocalAgentTransportError::Identity(
            "A peer process has a zero PID.".to_string(),
        ));
    }
    let process = OwnedHandle::new(
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, 0, pid) },
        "The peer process could not be opened for identity proof",
    )
    .map_err(|error| LocalAgentTransportError::Identity(error.to_string()))?;
    if unsafe { GetProcessId(process.raw()) } != pid {
        return Err(LocalAgentTransportError::Identity(
            "The peer process handle does not match its PID.".to_string(),
        ));
    }

    let mut image = vec![0_u16; 32_768];
    let mut image_len = image.len() as u32;
    if unsafe { QueryFullProcessImageNameW(process.raw(), 0, image.as_mut_ptr(), &mut image_len) }
        == 0
        || image_len == 0
        || image_len as usize >= image.len()
    {
        return Err(identity_io_error(
            "The peer process image could not be read",
        ));
    }
    image.truncate(image_len as usize);
    let image_path = OsString::from_wide(&image).into_string().map_err(|_| {
        LocalAgentTransportError::Identity(
            "The peer process image path is not Unicode.".to_string(),
        )
    })?;

    let mut creation = Default::default();
    let mut exit = Default::default();
    let mut kernel = Default::default();
    let mut user = Default::default();
    if unsafe {
        GetProcessTimes(
            process.raw(),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    } == 0
    {
        return Err(identity_io_error(
            "The peer process start time could not be read",
        ));
    }
    let started_100ns = ((creation.dwHighDateTime as u64) << 32) | creation.dwLowDateTime as u64;
    let mut session_id = 0_u32;
    if unsafe { ProcessIdToSessionId(pid, &mut session_id) } == 0 {
        return Err(identity_io_error(
            "The peer process Windows session could not be read",
        ));
    }
    let user_sid = process_user_sid(process.raw())?;
    let identity = LocalProcessIdentity {
        pid,
        started_100ns,
        session_id,
        user_sid,
        image_path,
    };
    validate_identity_claim(&identity)?;
    Ok(VerifiedProcess {
        identity,
        _process: process,
    })
}

fn current_user_sid() -> Result<String, LocalAgentTransportError> {
    Ok(inspect_process(unsafe { GetCurrentProcessId() })?
        .identity
        .user_sid)
}

fn process_user_sid(process: HANDLE) -> Result<String, LocalAgentTransportError> {
    let mut token = std::ptr::null_mut();
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return Err(identity_io_error(
            "The peer process token could not be opened",
        ));
    }
    let token = OwnedHandle::new(token, "The peer process token could not be retained")
        .map_err(|error| LocalAgentTransportError::Identity(error.to_string()))?;
    let mut needed = 0_u32;
    unsafe {
        GetTokenInformation(token.raw(), TokenUser, std::ptr::null_mut(), 0, &mut needed);
    }
    if needed < std::mem::size_of::<TOKEN_USER>() as u32 || needed > 64 * 1024 {
        return Err(LocalAgentTransportError::Identity(
            "The peer TokenUser result has invalid bounds.".to_string(),
        ));
    }
    let words = (needed as usize).div_ceil(std::mem::size_of::<usize>());
    let mut storage = vec![0_usize; words];
    if unsafe {
        GetTokenInformation(
            token.raw(),
            TokenUser,
            storage.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    } == 0
    {
        return Err(identity_io_error(
            "The peer TokenUser result could not be read",
        ));
    }
    let token_user = unsafe { &*(storage.as_ptr().cast::<TOKEN_USER>()) };
    if token_user.User.Sid.is_null() {
        return Err(LocalAgentTransportError::Identity(
            "The peer user SID is missing.".to_string(),
        ));
    }
    let mut sid_text = std::ptr::null_mut();
    if unsafe { ConvertSidToStringSidW(token_user.User.Sid, &mut sid_text) } == 0
        || sid_text.is_null()
    {
        return Err(identity_io_error(
            "The peer user SID could not be serialized",
        ));
    }
    let allocation = LocalAllocation(sid_text.cast());
    let mut len = 0_usize;
    while len < 184 && unsafe { *sid_text.add(len) } != 0 {
        len += 1;
    }
    if len == 0 || len == 184 {
        return Err(LocalAgentTransportError::Identity(
            "The peer user SID string has invalid bounds.".to_string(),
        ));
    }
    let result = OsString::from_wide(unsafe { std::slice::from_raw_parts(sid_text, len) })
        .into_string()
        .map_err(|_| {
            LocalAgentTransportError::Identity("The peer user SID is not Unicode.".to_string())
        });
    drop(allocation);
    result
}

fn overlapped_write(
    handle: HANDLE,
    bytes: &[u8],
    limit: usize,
    timeout_ms: u32,
    label: &str,
) -> Result<(), LocalAgentTransportError> {
    if bytes.is_empty() || bytes.len() > limit || bytes.len() > u32::MAX as usize {
        return Err(LocalAgentTransportError::Protocol(format!(
            "The {label} message has invalid bounds."
        )));
    }
    let event = OwnedHandle::new(
        unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) },
        "The pipe write event could not be created",
    )?;
    let mut overlapped = OVERLAPPED {
        hEvent: event.raw(),
        ..Default::default()
    };
    let mut written = 0_u32;
    let ok = unsafe {
        WriteFile(
            handle,
            bytes.as_ptr(),
            bytes.len() as u32,
            &mut written,
            &mut overlapped,
        )
    };
    if ok == 0 {
        if unsafe { GetLastError() } != ERROR_IO_PENDING {
            return Err(io_error(&format!("The {label} could not start")));
        }
        wait_overlapped(
            handle,
            &mut overlapped,
            event.raw(),
            &mut written,
            timeout_ms,
            label,
        )?;
    }
    if written as usize != bytes.len() {
        return Err(LocalAgentTransportError::Protocol(format!(
            "The {label} was partial."
        )));
    }
    Ok(())
}

fn overlapped_read_message(
    handle: HANDLE,
    limit: usize,
    timeout_ms: u32,
    label: &str,
) -> Result<SensitiveBytes, LocalAgentTransportError> {
    if limit == 0 || limit > u32::MAX as usize {
        return Err(LocalAgentTransportError::Protocol(format!(
            "The {label} limit is invalid."
        )));
    }
    let event = OwnedHandle::new(
        unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) },
        "The pipe read event could not be created",
    )?;
    let mut overlapped = OVERLAPPED {
        hEvent: event.raw(),
        ..Default::default()
    };
    let mut buffer = SensitiveBytes::new(limit);
    let mut read = 0_u32;
    let ok = unsafe {
        ReadFile(
            handle,
            buffer.as_mut_slice().as_mut_ptr(),
            limit as u32,
            &mut read,
            &mut overlapped,
        )
    };
    if ok == 0 {
        let error = unsafe { GetLastError() };
        if error == ERROR_MORE_DATA {
            return Err(LocalAgentTransportError::Protocol(format!(
                "The {label} exceeds its fixed bound."
            )));
        }
        if error != ERROR_IO_PENDING {
            return Err(io_error(&format!("The {label} could not start")));
        }
        let wait = unsafe { WaitForSingleObject(event.raw(), timeout_ms) };
        if wait == WAIT_TIMEOUT {
            cancel_and_drain(handle, &mut overlapped);
            return Err(LocalAgentTransportError::Timeout(format!(
                "Timed out during {label}."
            )));
        }
        if wait != WAIT_OBJECT_0 {
            cancel_and_drain(handle, &mut overlapped);
            return Err(io_error(&format!("Waiting for {label} failed")));
        }
        if unsafe { GetOverlappedResult(handle, &overlapped, &mut read, 0) } == 0 {
            let completion_error = unsafe { GetLastError() };
            if completion_error == ERROR_MORE_DATA {
                return Err(LocalAgentTransportError::Protocol(format!(
                    "The {label} exceeds its fixed bound."
                )));
            }
            return Err(LocalAgentTransportError::Io(format!(
                "Completing {label} failed: {}",
                std::io::Error::from_raw_os_error(completion_error as i32)
            )));
        }
    }
    if read == 0 || read as usize > limit {
        return Err(LocalAgentTransportError::Protocol(format!(
            "The {label} made no valid progress."
        )));
    }
    buffer.truncate(read as usize);
    Ok(buffer)
}

fn wait_overlapped(
    handle: HANDLE,
    overlapped: &mut OVERLAPPED,
    event: HANDLE,
    transferred: &mut u32,
    timeout_ms: u32,
    label: &str,
) -> Result<(), LocalAgentTransportError> {
    let wait = unsafe { WaitForSingleObject(event, timeout_ms) };
    if wait == WAIT_TIMEOUT {
        cancel_and_drain(handle, overlapped);
        return Err(LocalAgentTransportError::Timeout(format!(
            "Timed out during {label}."
        )));
    }
    if wait != WAIT_OBJECT_0 {
        cancel_and_drain(handle, overlapped);
        return Err(io_error(&format!("Waiting for {label} failed")));
    }
    if unsafe { GetOverlappedResult(handle, overlapped, transferred, 0) } == 0 {
        return Err(io_error(&format!("Completing {label} failed")));
    }
    Ok(())
}

fn cancel_and_drain(handle: HANDLE, overlapped: &mut OVERLAPPED) {
    let mut ignored = 0_u32;
    unsafe {
        CancelIoEx(handle, overlapped);
        // OVERLAPPED points to stack memory; it must remain alive until the
        // cancellation completes.
        GetOverlappedResult(handle, overlapped, &mut ignored, 1);
    }
}

fn bounded_error(message: &str) -> String {
    if message.len() <= super::MAX_ERROR_BYTES {
        message.to_string()
    } else {
        "The transport rejected an oversized error message.".to_string()
    }
}

fn wide(value: &str) -> Vec<u16> {
    OsStr::new(value)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn io_error(label: &str) -> LocalAgentTransportError {
    LocalAgentTransportError::Io(format!("{label}: {}", std::io::Error::last_os_error()))
}

fn identity_io_error(label: &str) -> LocalAgentTransportError {
    LocalAgentTransportError::Identity(format!("{label}: {}", std::io::Error::last_os_error()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn raw_status_exchange(
        endpoint: &str,
        request_id: &str,
        acknowledgement: Option<&[u8]>,
    ) -> OwnedHandle {
        let pipe = open_pipe_client(endpoint, 3_000).unwrap();
        let request = AgentRequest {
            protocol: PROTOCOL_VERSION.to_string(),
            request_id: request_id.to_string(),
            token: None,
            method: crate::AgentMethod::Status,
            params: serde_json::Value::Null,
        };
        let encoded = serde_json::to_vec(&request).unwrap();
        overlapped_write(
            pipe.raw(),
            &encoded,
            MAX_REQUEST_BYTES,
            3_000,
            "test request write",
        )
        .unwrap();
        let response_bytes =
            overlapped_read_message(pipe.raw(), MAX_RESPONSE_BYTES, 3_000, "test response read")
                .unwrap();
        let response: AgentResponse = serde_json::from_slice(response_bytes.as_slice()).unwrap();
        assert!(response.ok);
        assert_eq!(response.request_id, request_id);
        if let Some(acknowledgement) = acknowledgement {
            overlapped_write(
                pipe.raw(),
                acknowledgement,
                RESPONSE_CONSUMED_ACK.len(),
                3_000,
                "test response acknowledgement",
            )
            .unwrap();
        }
        pipe
    }

    #[test]
    fn response_consumption_acknowledgement_is_exact() {
        assert!(validate_response_consumed_ack(RESPONSE_CONSUMED_ACK).is_ok());
        assert!(validate_response_consumed_ack(b"").is_err());
        assert!(validate_response_consumed_ack(b"codehangar-response-consumed/0").is_err());
        let mut trailing = RESPONSE_CONSUMED_ACK.to_vec();
        trailing.push(0);
        assert!(validate_response_consumed_ack(&trailing).is_err());
    }

    #[test]
    fn malformed_response_ack_is_connection_local_and_never_redispatches() {
        let calls = Arc::new(AtomicUsize::new(0));
        let handler_calls = Arc::clone(&calls);
        let handler: RequestHandler = Arc::new(move |request| {
            handler_calls.fetch_add(1, Ordering::SeqCst);
            AgentResponse::success(
                request.request_id.clone(),
                serde_json::json!({ "local": true }),
            )
        });
        let endpoint_id = crate::random_token(16).unwrap();
        let server =
            LocalAgentServer::start_for_test(&endpoint_id, handler, Duration::from_millis(500))
                .unwrap();

        let malformed = raw_status_exchange(server.endpoint(), "malformed-ack", Some(b"wrong"));
        drop(malformed);

        let client = LocalAgentClient::new(server.endpoint(), server.process_identity().clone())
            .unwrap()
            .with_timeout(Duration::from_secs(2))
            .unwrap();
        let response = client
            .call(&AgentRequest {
                protocol: PROTOCOL_VERSION.to_string(),
                request_id: "after-malformed-ack".to_string(),
                token: None,
                method: crate::AgentMethod::Status,
                params: serde_json::Value::Null,
            })
            .unwrap();
        assert!(response.ok);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn missing_response_acks_time_out_and_release_every_server_slot() {
        let calls = Arc::new(AtomicUsize::new(0));
        let handler_calls = Arc::clone(&calls);
        let handler: RequestHandler = Arc::new(move |request| {
            handler_calls.fetch_add(1, Ordering::SeqCst);
            AgentResponse::success(
                request.request_id.clone(),
                serde_json::json!({ "local": true }),
            )
        });
        let endpoint_id = crate::random_token(16).unwrap();
        let server =
            LocalAgentServer::start_for_test(&endpoint_id, handler, Duration::from_secs(2))
                .unwrap();
        let held = (0..MAX_LIVE_PIPE_CLIENTS)
            .map(|sequence| {
                raw_status_exchange(server.endpoint(), &format!("missing-ack-{sequence}"), None)
            })
            .collect::<Vec<_>>();
        assert_eq!(calls.load(Ordering::SeqCst), MAX_LIVE_PIPE_CLIENTS);

        std::thread::sleep(Duration::from_millis(2_250));
        let client = LocalAgentClient::new(server.endpoint(), server.process_identity().clone())
            .unwrap()
            .with_timeout(Duration::from_secs(2))
            .unwrap();
        let response = client
            .call(&AgentRequest {
                protocol: PROTOCOL_VERSION.to_string(),
                request_id: "after-missing-acks".to_string(),
                token: None,
                method: crate::AgentMethod::Status,
                params: serde_json::Value::Null,
            })
            .unwrap();
        assert!(response.ok);
        assert_eq!(calls.load(Ordering::SeqCst), MAX_LIVE_PIPE_CLIENTS + 1);
        drop(held);
    }
}
