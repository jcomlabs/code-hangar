//! Local credential handling shared by Code Hangar's desktop AI edition and
//! its local stdio sidecar.
//!
//! This crate deliberately has no network client. URL parsing is used only to
//! validate a configured destination and bind a credential to its exact
//! scheme, host, and port before it is stored in Windows Credential Manager.

pub mod automation_cli;
pub mod general_keys;
pub mod key_import;
pub mod vault;

pub use key_import::{endpoint_host, endpoint_origin, validate_remote_endpoint};
