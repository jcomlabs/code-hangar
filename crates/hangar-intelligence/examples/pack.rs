//! Offline maintainer tool, never called by the installed application.
use hangar_intelligence::packs;
use std::path::Path;
fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 4 {
        return Err(
            "Usage: pack <profile> <verified-resource-directory> <new-output.chmodel>".into(),
        );
    }
    let manifest = packs::catalog()
        .into_iter()
        .find(|m| m.profile == args[1])
        .ok_or("Unknown profile")?;
    packs::write_pack(Path::new(&args[2]), Path::new(&args[3]), &manifest)
}
