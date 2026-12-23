#[cfg(debug_assertions)]
fn main() {
    std::process::exit(code_hangar_cli::run(std::env::args_os()));
}

// `--all-features --release` remains a valid security lane. In that build the
// debug-only CLI hooks do not exist and this non-shipped proof wrapper is inert.
#[cfg(not(debug_assertions))]
fn main() {
    std::process::exit(70);
}
