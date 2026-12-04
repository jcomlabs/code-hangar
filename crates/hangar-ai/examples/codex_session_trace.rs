//! Diagnostic trace of the exact Codex App Server session Code Hangar runs for an
//! explanation. Explicit, synthetic-only; never run by the test suite.
//! Usage: codex_session_trace <codex.exe> [model]
//! Prints every JSON-RPC frame sent and received (account fields redacted), then
//! the child's full stderr and exit code. Sends only a synthetic function.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn redact(mut value: Value) -> Value {
    if let Some(account) = value.pointer_mut("/result/account") {
        if let Some(object) = account.as_object_mut() {
            for key in ["email", "name", "userId", "accountId", "planType"] {
                if object.contains_key(key) {
                    object.insert(key.into(), json!("<redacted>"));
                }
            }
        }
    }
    value
}

fn main() -> Result<(), String> {
    let executable = std::env::args()
        .nth(1)
        .ok_or("Provide the Codex executable path.")?;
    let model = std::env::args().nth(2).unwrap_or_default();
    let workspace =
        std::env::temp_dir().join(format!("code-hangar-codex-trace-{}", std::process::id()));
    std::fs::create_dir_all(&workspace).map_err(|e| e.to_string())?;
    let args = ["app-server", "--listen", "stdio://"];
    println!("COMMAND: {executable} {}", args.join(" "));
    println!("CWD: {}", workspace.display());
    let mut child = Command::new(&executable)
        .args(args)
        .env_remove("OPENAI_BASE_URL")
        .env_remove("OPENAI_API_KEY")
        .env_remove("CODEX_API_KEY")
        .current_dir(&workspace)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("spawn failed: {e}"))?;
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let stderr_thread = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        text
    });
    let (tx, rx) = std::sync::mpsc::channel::<Value>();
    std::thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            if let Ok(value) = serde_json::from_str::<Value>(&line) {
                if tx.send(value).is_err() {
                    break;
                }
            } else {
                println!("NON-JSON STDOUT: {line}");
            }
        }
    });
    let mut send = |frame: Value| -> Result<(), String> {
        println!(">>> {frame}");
        let mut bytes = serde_json::to_vec(&frame).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        stdin
            .write_all(&bytes)
            .and_then(|_| stdin.flush())
            .map_err(|e| format!("write failed: {e}"))
    };
    let deadline = Instant::now() + Duration::from_secs(120);
    let wait_id = |id: u64, rx: &std::sync::mpsc::Receiver<Value>| -> Option<Value> {
        while Instant::now() < deadline {
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(frame) => {
                    println!("<<< {}", redact(frame.clone()));
                    if frame.get("id").and_then(Value::as_u64) == Some(id) {
                        return Some(frame);
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => return None,
            }
        }
        None
    };
    send(
        json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"code_hangar","title":"Code Hangar","version":env!("CARGO_PKG_VERSION")},"capabilities":{"experimentalApi":true}}}),
    )?;
    wait_id(1, &rx);
    send(json!({"method":"initialized","params":{}}))?;
    send(json!({"id":2,"method":"account/read","params":{"refreshToken":false}}))?;
    wait_id(2, &rx);
    send(json!({"id":3,"method":"config/read","params":{"includeLayers":false}}))?;
    let config = wait_id(3, &rx)
        .map(|f| f["result"]["config"].clone())
        .unwrap_or(Value::Null);
    let params = hangar_ai::codex_oauth::explanation_thread_params(
        &workspace.to_string_lossy(),
        &model,
        "Explain the supplied synthetic function in one sentence. Do not use tools.",
        &config,
    )?;
    send(json!({"id":4,"method":"thread/start","params":params}))?;
    let thread = wait_id(4, &rx);
    if let Some(thread_id) = thread
        .as_ref()
        .and_then(|f| f.pointer("/result/thread/id"))
        .and_then(Value::as_str)
    {
        let turn = hangar_ai::codex_oauth::explanation_turn_params(
            thread_id,
            "function add(a: number, b: number) { return a + b; }",
        );
        send(json!({"id":5,"method":"turn/start","params":turn}))?;
        while Instant::now() < deadline {
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(frame) => {
                    println!("<<< {}", redact(frame.clone()));
                    let method = frame.get("method").and_then(Value::as_str).unwrap_or("");
                    if method == "turn/completed" || method == "error" {
                        if method == "error" {
                            // keep reading briefly: the turn usually completes with a status afterwards
                            continue;
                        }
                        break;
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => break,
            }
        }
    }
    let _ = child.kill();
    let status = child.wait().map_err(|e| e.to_string())?;
    let stderr_text = stderr_thread.join().unwrap_or_default();
    println!("EXIT: {status}");
    println!("STDERR ({} bytes):\n{stderr_text}", stderr_text.len());
    let _ = std::fs::remove_dir_all(&workspace);
    Ok(())
}
