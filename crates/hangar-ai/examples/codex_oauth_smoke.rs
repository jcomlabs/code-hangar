//! Explicit, synthetic-only integration probe; never run by the test suite.
fn main() -> Result<(), String> {
    let executable = std::env::args()
        .nth(1)
        .ok_or("Provide the installed Codex executable path.")?;
    let response = hangar_ai::codex_oauth::explain(
        &executable,
        "",
        "Explain the supplied synthetic function in one sentence. Do not use tools.",
        "function add(a: number, b: number) { return a + b; }",
    )?;
    println!("{response}");
    Ok(())
}
