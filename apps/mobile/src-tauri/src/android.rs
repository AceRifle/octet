//! The little Kotlin beside the generated Android project
//! (`gen/android/app/src/main/java/app/octet/mobile/OctetPlugin.kt`),
//! reached from Rust as a plugin of the app itself: the key store, the
//! phone's model name and the app's version, handing an update to Android's
//! installer, going to the background, the switch *Stay connected for
//! notifications* and what a tap on one of its notifications asked for.
//!
//! `run_mobile_plugin` waits for Android's main thread, which runs the
//! Kotlin: it is only ever called off that thread (commands run on the
//! async runtime, sealing in `spawn_blocking`).

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::plugin::{Builder, PluginHandle, TauriPlugin};
use tauri::{Manager, Runtime};

use crate::phone::Seal;
use crate::{StayConnected, Tap};

/// The Kotlin side, once the plugin was set up (managed state).
pub struct Kotlin<R: Runtime>(PluginHandle<R>);

impl<R: Runtime> Clone for Kotlin<R> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

pub fn plugin<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("octet")
        .setup(|app, api| {
            let handle = api.register_android_plugin("app.octet.mobile", "OctetPlugin")?;
            app.manage(Kotlin(handle));
            Ok(())
        })
        .build()
}

#[derive(Serialize)]
struct Bytes<'a> {
    data: &'a str,
}

#[derive(Deserialize)]
struct Data {
    data: String,
}

fn said(err: impl std::fmt::Display) -> String {
    format!("{err}")
}

impl<R: Runtime> Kotlin<R> {
    fn bytes(&self, command: &str, input: &[u8]) -> Result<Vec<u8>, String> {
        let encoded = STANDARD.encode(input);
        let out: Data = self.0.run_mobile_plugin(command, Bytes { data: &encoded }).map_err(said)?;
        STANDARD.decode(out.data).map_err(said)
    }

    /// What Android says about the phone and the app.
    pub fn info(&self) -> Result<Info, String> {
        self.0.run_mobile_plugin("info", Nothing {}).map_err(said)
    }

    /// Whether Android lets the app hand an update to its installer without
    /// first asking the person to allow it.
    pub fn can_install(&self) -> Result<bool, String> {
        let out: CanInstall = self.0.run_mobile_plugin("canInstall", Nothing {}).map_err(said)?;
        Ok(out.can_install)
    }

    /// Hand `cache/update/Octet.apk` to Android's installer (the Kotlin
    /// takes no name or path: it is always that file).
    pub fn install_apk(&self) -> Result<(), String> {
        let _: Value = self.0.run_mobile_plugin("installApk", Nothing {}).map_err(said)?;
        Ok(())
    }

    /// Send the app to the background (Back on the first screen).
    pub fn leave_app(&self) -> Result<(), String> {
        let _: Value = self.0.run_mobile_plugin("leaveApp", Nothing {}).map_err(said)?;
        Ok(())
    }

    /// Whether the phone stays connected for notifications.
    pub fn stay_connected(&self) -> Result<StayConnected, String> {
        self.0.run_mobile_plugin("stayConnected", Nothing {}).map_err(said)
    }

    /// Switch it on (with the app's data folder, where `connect/` is) or
    /// off. On asks Android first whether the app may show notifications,
    /// and waits for the person's answer.
    pub fn set_stay_connected(&self, on: bool, dir: Option<&str>) -> Result<StayConnected, String> {
        self.0.run_mobile_plugin("setStayConnected", Stay { on, dir }).map_err(said)
    }

    /// What a tap on a notification asked for, once.
    pub fn notification_opened(&self) -> Result<Option<Tap>, String> {
        let tap: MaybeTap = self.0.run_mobile_plugin("notificationOpened", Nothing {}).map_err(said)?;
        Ok(tap.machine.map(|machine| Tap { machine, thread: tap.thread }))
    }
}

#[derive(Serialize)]
struct Stay<'a> {
    on: bool,
    dir: Option<&'a str>,
}

#[derive(Deserialize)]
struct MaybeTap {
    #[serde(default)]
    machine: Option<String>,
    #[serde(default)]
    thread: Option<String>,
}

#[derive(Serialize)]
struct Nothing {}

/// What the Kotlin side's `info` answers.
#[derive(Deserialize)]
pub struct Info {
    /// The phone's model name (`Build.MODEL`); empty when Android has none.
    #[serde(default)]
    pub model: String,
    /// The app's version as Android installed it (`versionName`).
    #[serde(default)]
    pub version: String,
}

/// What the Kotlin side's `canInstall` answers.
#[derive(Deserialize)]
struct CanInstall {
    #[serde(rename = "canInstall", default)]
    can_install: bool,
}

impl<R: Runtime> Seal for Kotlin<R> {
    fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, String> {
        self.bytes("seal", plain)
    }

    fn open(&self, sealed: &[u8]) -> Result<Vec<u8>, String> {
        self.bytes("open", sealed)
    }
}
