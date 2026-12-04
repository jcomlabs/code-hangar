//! A file that is not text is a fact about the file, not a gap in the scan.
//!
//! Found on a real machine: `Review & clean` refused on every project, saying
//! "a subtree or inventory entry is incomplete". The entry was
//! `docs/assets/screenshot-review-inbox.jpg`, with the reason "Could not verify
//! local text: invalid utf-8 sequence of 1 bytes from index 0". Everything under
//! a `docs/` folder counts as context, so the scanner opened a JPEG as UTF-8,
//! the decode failed, and the failure was recorded against the inventory.
//! Cleanup fails closed on any incomplete entry — correctly — so one screenshot
//! disabled the feature for the whole app, permanently, with no way to see why.
//!
//! Two things had to change and both are asserted here: a known-binary
//! extension is never opened as text, and if something non-text reaches the read
//! anyway, `InvalidData` leaves the entry complete instead of condemning the
//! inventory. Real read failures — denied, vanished, an I/O fault — must still
//! fail closed, which is why the second fix is narrowed to that one error kind.

use hangar_fs::scan_markdown_context_root;
use std::fs;

#[test]
fn a_binary_beside_the_docs_leaves_the_inventory_complete() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    fs::create_dir_all(root.join("docs/assets")).unwrap();

    fs::write(root.join("README.md"), "# Project\n\nProse.\n").unwrap();
    fs::write(
        root.join("docs/architecture.md"),
        "# Architecture\n\nMore prose.\n",
    )
    .unwrap();

    // The exact shape that was found: an image sitting beside the prose it
    // illustrates. The bytes are a real JPEG header, so nothing about this is
    // valid UTF-8.
    fs::write(
        root.join("docs/assets/screenshot.jpg"),
        [
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00, 0x01,
        ],
    )
    .unwrap();

    // And the case the extension list cannot catch: something named like text
    // that is not. This must reach the read and still leave the entry alone.
    fs::write(root.join("docs/corrupt.md"), [0x23, 0x20, 0xC3, 0x28, 0x0A]).unwrap();

    let outcome = scan_markdown_context_root(root).expect("the scan itself must succeed");

    let flagged: Vec<_> = outcome
        .files
        .iter()
        .filter(|file| !file.fully_scanned || file.scan_error.is_some())
        .map(|file| {
            format!(
                "{} ({})",
                file.relative_path,
                file.scan_error.as_deref().unwrap_or("never finished")
            )
        })
        .collect();

    assert!(
        flagged.is_empty(),
        "a non-text file must not make the inventory look incomplete, but these were flagged: {flagged:?}"
    );

    // The prose beside it is still indexed — the fix must not have bought a
    // clean inventory by indexing nothing.
    let indexed: Vec<&str> = outcome
        .files
        .iter()
        .filter(|file| file.body.is_some())
        .map(|file| file.relative_path.as_str())
        .collect();
    assert!(
        indexed.contains(&"README.md") && indexed.contains(&"docs/architecture.md"),
        "the readable documents must still be indexed, got: {indexed:?}"
    );

    // And neither non-text file carries a body.
    for path in ["docs/assets/screenshot.jpg", "docs/corrupt.md"] {
        assert!(
            !indexed.contains(&path),
            "{path} is not text and must not be indexed as if it were"
        );
    }
}
