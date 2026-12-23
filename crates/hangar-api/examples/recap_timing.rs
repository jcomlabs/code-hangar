//! Local timing probe: how long one session file takes to turn into a change set.
//! `cargo run --example recap_timing -p hangar-api -- <session.jsonl>`; reads only.
fn main() {
    let path = std::env::args().nth(1).expect("session path");
    let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let started = std::time::Instant::now();
    match hangar_api::session_change_set(path) {
        Ok(set) => println!(
            "ok {} bytes in {:?}: files={} edits={} parsed={} omitted={}",
            size,
            started.elapsed(),
            set.files.len(),
            set.edit_count,
            set.parsed_records,
            set.omitted_records
        ),
        Err(error) => println!("error after {:?}: {error}", started.elapsed()),
    }
}
