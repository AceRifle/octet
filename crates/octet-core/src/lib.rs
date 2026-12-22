//! Shared building blocks for every Octet process (UI, engine, runner).
//!
//! Nothing in here talks to an AI vendor. It defines the vocabulary the
//! processes use with each other and the files they share on disk.

pub mod attachments;
pub mod event;
pub mod eventlog;
pub mod folder_link;
pub mod guard;
pub mod ipc;
pub mod model;
pub mod paths;
pub mod proc;
pub mod proto;
pub mod search;
pub mod session_cut;
pub mod shared;
pub mod text;

/// Version of this build, used for update checks and engine/runner handover.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The version this process presents itself as. Always [`VERSION`] in a
/// release build; test builds may pretend to be another version so that the
/// hand-over between versions can be exercised without publishing a release.
pub fn version() -> &'static str {
    static OVERRIDE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    OVERRIDE
        .get_or_init(|| {
            if cfg!(debug_assertions) {
                std::env::var("OCTET_VERSION_OVERRIDE")
                    .ok()
                    .filter(|version| !version.is_empty())
                    .or_else(installed_as)
            } else {
                None
            }
        })
        .as_deref()
        .unwrap_or(VERSION)
}

/// Test builds only: a program started from `versions/<name>/` calls itself
/// `<name>`. The pretend new version in the update test is then the new
/// version whoever starts it — the updater, or a window that got there first.
fn installed_as() -> Option<String> {
    let program = std::env::current_exe().ok()?;
    let folder = program.parent()?;
    if folder.parent()?.file_name()? != "versions" {
        return None;
    }
    folder.file_name()?.to_str().map(str::to_string)
}

/// Version of the engine wire protocol. Only ever extended, never changed in
/// place, so a newer engine can keep talking to runners from an older build.
pub const PROTOCOL: u32 = 1;

pub fn new_id() -> String {
    uuid::Uuid::now_v7().simple().to_string()
}

/// A random UUID in its usual written form (with hyphens), for a vendor's
/// program that wants one: the id of a message, or of a conversation.
pub fn new_uuid() -> String {
    uuid::Uuid::new_v4().hyphenated().to_string()
}
