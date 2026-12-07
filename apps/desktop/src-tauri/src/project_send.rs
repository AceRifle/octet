//! Sending a packed project of this computer's engine to another computer
//! of the Connect: reads the pack file piece by piece and forwards it
//! through [`octet_window::elsewhere::send_project`], and lets the page
//! stop a copy that is still being sent.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use octet_core::attachments::is_plain;
use octet_core::paths::Paths;
use octet_core::proto::ProjectSent;
use octet_window::elsewhere;
use octet_window::Connect;
use tauri::State;

use crate::bridge::Bridge;

/// The copies this window is sending, by their id: set one's flag to stop it.
#[derive(Default)]
pub struct Sending {
    active: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl Sending {
    fn start(&self, take: &str) -> Result<Arc<AtomicBool>, String> {
        let mut active = self.active.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if active.contains_key(take) {
            return Err("That copy is being sent already.".to_string());
        }
        let flag = Arc::new(AtomicBool::new(false));
        active.insert(take.to_string(), flag.clone());
        Ok(flag)
    }

    fn finish(&self, take: &str) {
        self.active.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(take);
    }

    /// Ask a copy this window is sending to stop; does nothing if it is not
    /// being sent.
    pub fn stop(&self, take: &str) {
        if let Some(flag) = self.active.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(take) {
            flag.store(true, Ordering::Release);
        }
    }
}

/// Removes a copy's stop flag whenever sending ends, also on an error or a
/// dropped future.
struct Active {
    sending: Arc<Sending>,
    take: String,
}

impl Drop for Active {
    fn drop(&mut self) {
        self.sending.finish(&self.take);
    }
}

/// Send the pack `pack` of this computer's engine to `machine` as the copy
/// `take` (plain function, for the tests).
#[allow(clippy::too_many_arguments)]
pub async fn send_pack(
    paths: &Paths,
    sending: &Arc<Sending>,
    connect: &Connect,
    machine: String,
    pack: String,
    take: String,
    about: ProjectSent,
    into: Option<PathBuf>,
) -> Result<PathBuf, String> {
    if !is_plain(&pack) || !is_plain(&take) {
        return Err("That is not a copy this window can send.".to_string());
    }
    let file = paths.project_pack_file(&pack);
    let Some(to) = connect.elsewhere(Some(machine.clone())).await? else {
        return Err("A project is copied to another computer of yours, not to this one.".to_string());
    };
    // (A copy only reads: it says so itself, with its own sentence.)
    if !to.copy && !elsewhere::takes_projects(&connect.capabilities(Some(machine)).await?) {
        return Err(elsewhere::too_old_for_projects(&to.name));
    }
    let flag = sending.start(&take)?;
    let _active = Active { sending: sending.clone(), take: take.clone() };
    elsewhere::send_project(connect, &to, &take, &about, into, &file, &flag).await
}

/// Send a packed project of this computer to another machine of the Connect.
/// Progress arrives as `octet:upload` events carrying `take` as `id`.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn send_project(
    bridge: State<'_, Arc<Bridge>>,
    sending: State<'_, Arc<Sending>>,
    connect: State<'_, Connect>,
    machine: String,
    pack: String,
    take: String,
    about: ProjectSent,
    into: Option<PathBuf>,
) -> Result<PathBuf, String> {
    send_pack(&bridge.paths, sending.inner(), &connect, machine, pack, take, about, into).await
}

/// Stop sending a packed project that this window is currently uploading.
#[tauri::command]
pub fn send_project_stop(sending: State<'_, Arc<Sending>>, take: String) {
    sending.stop(&take);
}
