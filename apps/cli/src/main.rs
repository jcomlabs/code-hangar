#[cfg(test)]
extern crate hangar_test_fixtures as _;

fn main() {
    let code = code_hangar_cli::run(std::env::args_os());
    std::process::exit(code);
}
