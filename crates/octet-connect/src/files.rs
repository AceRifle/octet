//! What Connect keeps on disk, under `<home>/connect/`.
//!
//! Three small JSON files, each written whole to a temporary file and
//! renamed, readable by their owner only where the system has such a
//! thing. They hold public halves of keys and names. No private key, no
//! pairing code and nothing that travels in a `frame` is ever written.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use octet_core::paths::Paths;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::keys;
use crate::wire::Rights;

/// The hub's own settings (`hub.json`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct HubFile {
    /// The port on 127.0.0.1 the hub listens on.
    pub port: u16,
    /// The address devices reach the hub at from outside (what
    /// `tailscale serve` gives it), once it is known. Pairing links carry
    /// it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// What the hub is called on the devices.
    pub name: String,
    /// The public half of the hub's key.
    pub public_key: String,
    /// What `octet connect setup` switched on in Tailscale for this hub,
    /// so that removing Connect switches off exactly that and nothing else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tailscale: Option<TailscaleServe>,
    /// The device id of the computer this hub runs on (`add_machine`
    /// writes it down). That device is never removed from the hub: taking
    /// Connect off its own computer is `octet connect remove`. A `hub.json`
    /// from before this was kept has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own_device: Option<String>,
    /// A new device waits after its pairing link until it is let in from a
    /// device that may do everything, or at this computer (`waiting` in
    /// its record). Off (or absent): it is in at once, as before.
    #[serde(default, skip_serializing_if = "is_false")]
    pub approval: bool,
    /// The address is reachable from the whole internet. While it is,
    /// new devices always have to be let in (`approval` is on, and cannot
    /// be switched off).
    #[serde(default, skip_serializing_if = "is_false")]
    pub public: bool,
}

impl HubFile {
    /// Whether a new device has to be let in.
    pub fn lets_in(&self) -> bool {
        self.approval || self.public
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// What `octet connect publish` made at Cloudflare for this hub: the name
/// devices reach it at, and the tunnel that carries it. Kept in `hub.json`
/// as `cloudflare`, beside [`HubFile`]'s fields but outside the type (so
/// that code which builds a `HubFile` of its own needs no change): every
/// writer of `hub.json` keeps it ([`write_hub`]), and only
/// [`write_hub_with`] sets or clears it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Cloudflare {
    /// The host name, `octet.example.com`.
    pub name: String,
    /// The tunnel's id (a UUID): what `cloudflared` runs.
    pub tunnel: String,
    /// The tunnel's own name at Cloudflare (`octet-…`), for the sentences
    /// that say where to find it in Cloudflare's dashboard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tunnel_name: Option<String>,
}

/// What was switched on in Tailscale: `tailscale serve` passes this HTTPS
/// port on to the hub, inside the user's own Tailscale network.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct TailscaleServe {
    pub https_port: u16,
}

/// One device that may come in (`devices.json`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DeviceRecord {
    pub id: String,
    pub name: String,
    /// True for a computer that runs threads.
    #[serde(default)]
    pub machine: bool,
    pub rights: Rights,
    pub public_key: String,
    pub added: DateTime<Utc>,
    #[serde(default)]
    pub last_seen: Option<DateTime<Utc>>,
    /// It asked to come in (or, with `raise`, to do more than it may) and
    /// waits to be let in. Kept here so that a restart of the hub keeps it
    /// waiting, and its ten minutes running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<Waiting>,
}

impl DeviceRecord {
    /// Not let in yet: it may arrive, but do nothing else.
    pub fn outside(&self) -> bool {
        self.waiting.as_ref().is_some_and(|waiting| !waiting.raise)
    }
}

/// A device that waits to be let in, as it asked.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Waiting {
    /// The code both sides show (`keys::let_in_code`), `K7QM-2XFD`.
    pub code: String,
    /// When it asked. Ten minutes later it is refused.
    pub since: DateTime<Utc>,
    /// What it asked for: what it may do once it is let in, whether it runs
    /// threads, and its name.
    pub rights: Rights,
    #[serde(default)]
    pub machine: bool,
    pub name: String,
    /// It is in already and asks for more rights than it has (it joined
    /// again with a link for a device that may do everything). Letting it
    /// in raises them; refusing leaves it as it was.
    #[serde(default, skip_serializing_if = "is_false")]
    pub raise: bool,
}

/// On a computer that joined: which Connect, and as whom (`joined.json`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Joined {
    pub address: String,
    /// The public half of the hub's key, from the pairing link.
    pub hub_key: String,
    /// This computer's device id.
    pub device: String,
    pub name: String,
    /// True when this computer runs threads for the others.
    #[serde(default)]
    pub machine: bool,
}

pub fn hub_file(paths: &Paths) -> PathBuf {
    paths.connect_dir().join("hub.json")
}

pub fn devices_file(paths: &Paths) -> PathBuf {
    paths.connect_dir().join("devices.json")
}

pub fn joined_file(paths: &Paths) -> PathBuf {
    paths.connect_dir().join("joined.json")
}

pub fn read_hub(paths: &Paths) -> Result<Option<HubFile>> {
    read(&hub_file(paths))
}

/// Write `hub.json`. What was published at Cloudflare (`cloudflare`) stays
/// as it is in the file.
pub fn write_hub(paths: &Paths, hub: &HubFile) -> Result<()> {
    let kept = read_cloudflare(paths).ok().flatten();
    write_hub_with(paths, hub, kept.as_ref())
}

/// Write `hub.json` with `cloudflare` set to this (or gone, with `None`),
/// in one step.
pub fn write_hub_with(paths: &Paths, hub: &HubFile, cloudflare: Option<&Cloudflare>) -> Result<()> {
    let mut whole = serde_json::to_value(hub)?;
    if let (Some(fields), Some(cloudflare)) = (whole.as_object_mut(), cloudflare) {
        fields.insert("cloudflare".to_string(), serde_json::to_value(cloudflare)?);
    }
    write(&hub_file(paths), &whole)
}

/// What was published at Cloudflare for this hub, as `hub.json` says.
pub fn read_cloudflare(paths: &Paths) -> Result<Option<Cloudflare>> {
    #[derive(Deserialize)]
    struct Only {
        #[serde(default)]
        cloudflare: Option<Cloudflare>,
    }
    Ok(read::<Only>(&hub_file(paths))?.and_then(|only| only.cloudflare))
}

/// The devices that may come in. None yet is an empty list.
pub fn read_devices(paths: &Paths) -> Result<Vec<DeviceRecord>> {
    Ok(read(&devices_file(paths))?.unwrap_or_default())
}

pub fn write_devices(paths: &Paths, devices: &[DeviceRecord]) -> Result<()> {
    write(&devices_file(paths), &devices)
}

pub fn read_joined(paths: &Paths) -> Result<Option<Joined>> {
    read(&joined_file(paths))
}

pub fn write_joined(paths: &Paths, joined: &Joined) -> Result<()> {
    write(&joined_file(paths), joined)
}

/// Forget which Connect this computer joined.
pub fn clear_joined(paths: &Paths) -> Result<()> {
    match std::fs::remove_file(joined_file(paths)) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
    }
}

pub(crate) fn read<T: DeserializeOwned>(file: &Path) -> Result<Option<T>> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err).with_context(|| format!("{} cannot be read", file.display())),
    };
    let value =
        serde_json::from_str(&text).with_context(|| format!("{} is not what Octet wrote", file.display()))?;
    Ok(Some(value))
}

pub(crate) fn write<T: Serialize>(file: &Path, value: &T) -> Result<()> {
    let dir = file.parent().context("a file has a folder")?;
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    let name = file.file_name().and_then(|name| name.to_str()).unwrap_or("file");
    let scratch = dir.join(format!(".{name}.{}", keys::random_characters(8)));
    let written = octet_core::paths::write_private(&scratch, serde_json::to_string_pretty(value)?.as_bytes())
        .and_then(|()| std::fs::rename(&scratch, file));
    if written.is_err() {
        let _ = std::fs::remove_file(&scratch);
    }
    written.with_context(|| format!("{} cannot be written", file.display()))
}

/// A new device id: `d_` and 12 random characters.
pub fn device_id() -> String {
    format!("d_{}", keys::random_characters(12))
}

/// A name as it is kept: one line, no blanks around it, not endless, and
/// never empty.
pub fn tidy_name(name: &str) -> String {
    let one_line: String = name.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let name: String = one_line.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect();
    if name.is_empty() {
        "Device".to_string()
    } else {
        name
    }
}

/// `wanted`, or `wanted 2`, `wanted 3`, … when a device (other than
/// `except`) already has that name. Upper and lower case are the same name.
pub fn unique_name(devices: &[DeviceRecord], wanted: &str, except: Option<&str>) -> String {
    let wanted = tidy_name(wanted);
    let taken = |name: &str| {
        devices.iter().any(|device| {
            Some(device.id.as_str()) != except && device.name.to_lowercase() == name.to_lowercase()
        })
    };
    if !taken(&wanted) {
        return wanted;
    }
    (2..).map(|n| format!("{wanted} {n}")).find(|name| !taken(name)).unwrap_or(wanted)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> Paths {
        let root = std::env::temp_dir().join(format!("octet-connect-files-{name}-{}", octet_core::new_id()));
        Paths::at(root)
    }

    fn device(name: &str) -> DeviceRecord {
        DeviceRecord {
            id: device_id(),
            name: name.to_string(),
            machine: false,
            rights: Rights::Everything,
            public_key: "k".into(),
            added: Utc::now(),
            last_seen: None,
            waiting: None,
        }
    }

    #[test]
    fn files_are_written_whole_and_read_back() {
        let paths = scratch("round");
        assert_eq!(read_hub(&paths).unwrap(), None);
        assert_eq!(read_devices(&paths).unwrap(), vec![]);
        assert_eq!(read_joined(&paths).unwrap(), None);

        let hub = HubFile {
            port: 7300,
            address: None,
            name: "Server".into(),
            public_key: "k".into(),
            tailscale: None,
            own_device: None,
            approval: false,
            public: false,
        };
        write_hub(&paths, &hub).unwrap();
        assert_eq!(read_hub(&paths).unwrap(), Some(hub.clone()));
        let written = std::fs::read_to_string(hub_file(&paths)).unwrap();
        assert!(!written.contains("address") && !written.contains("tailscale"), "{written}");
        // A file from before the hub knew its own computer is read as it
        // is: it simply has none.
        assert!(!written.contains("own_device"), "{written}");
        let hub = HubFile { own_device: Some("d_own".into()), ..hub };
        write_hub(&paths, &hub).unwrap();
        assert_eq!(read_hub(&paths).unwrap(), Some(hub.clone()));
        let hub = HubFile { own_device: None, ..hub };
        let hub = HubFile { address: Some("wss://x.example".into()), ..hub };
        write_hub(&paths, &hub).unwrap();
        assert_eq!(read_hub(&paths).unwrap(), Some(hub.clone()));
        // What was switched on in Tailscale is kept beside it.
        let hub = HubFile { tailscale: Some(TailscaleServe { https_port: 8443 }), ..hub };
        write_hub(&paths, &hub).unwrap();
        assert_eq!(read_hub(&paths).unwrap(), Some(hub));
        let written = std::fs::read_to_string(hub_file(&paths)).unwrap();
        assert!(written.contains("\"https_port\": 8443"), "{written}");

        let devices = vec![device("Leo's PC"), device("Phone")];
        write_devices(&paths, &devices).unwrap();
        assert_eq!(read_devices(&paths).unwrap(), devices);

        let joined = Joined {
            address: "wss://x.example".into(),
            hub_key: "k".into(),
            device: "d_1".into(),
            name: "Leo's PC".into(),
            machine: true,
        };
        write_joined(&paths, &joined).unwrap();
        assert_eq!(read_joined(&paths).unwrap(), Some(joined));
        clear_joined(&paths).unwrap();
        clear_joined(&paths).unwrap();
        assert_eq!(read_joined(&paths).unwrap(), None);

        // Nothing is left over from writing.
        let mut names: Vec<String> = std::fs::read_dir(paths.connect_dir())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["devices.json", "hub.json"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(devices_file(&paths)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        std::fs::write(devices_file(&paths), "not json").unwrap();
        assert!(read_devices(&paths).is_err());
        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn what_was_published_stays_in_hub_json_until_it_is_cleared() {
        let paths = scratch("published");
        let hub = HubFile {
            port: 7300,
            address: Some("wss://octet.example.com".into()),
            name: "Server".into(),
            public_key: "k".into(),
            tailscale: None,
            own_device: None,
            approval: true,
            public: true,
        };
        write_hub(&paths, &hub).unwrap();
        assert_eq!(read_cloudflare(&paths).unwrap(), None);
        let published = Cloudflare {
            name: "octet.example.com".into(),
            tunnel: "6ff42ae2-765d-4adf-8112-31c55c1551ef".into(),
            tunnel_name: Some("octet-k3j9x2pq".into()),
        };
        write_hub_with(&paths, &hub, Some(&published)).unwrap();
        assert_eq!(read_cloudflare(&paths).unwrap(), Some(published.clone()));
        // Whoever writes the hub's settings without knowing of it keeps it.
        let renamed = HubFile { name: "Den".into(), ..hub.clone() };
        write_hub(&paths, &renamed).unwrap();
        assert_eq!(read_hub(&paths).unwrap(), Some(renamed.clone()));
        assert_eq!(read_cloudflare(&paths).unwrap(), Some(published));
        let written = std::fs::read_to_string(hub_file(&paths)).unwrap();
        assert!(written.contains("\"cloudflare\""), "{written}");
        assert!(written.contains("\"tunnel\": \"6ff42ae2-765d-4adf-8112-31c55c1551ef\""), "{written}");
        // Cleared in one step.
        write_hub_with(&paths, &renamed, None).unwrap();
        assert_eq!(read_cloudflare(&paths).unwrap(), None);
        assert_eq!(read_hub(&paths).unwrap(), Some(renamed));
        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn names_are_unique_whatever_their_case() {
        let mut devices = vec![device("Leo's PC")];
        assert_eq!(unique_name(&devices, "Phone", None), "Phone");
        assert_eq!(unique_name(&devices, "leo's pc", None), "leo's pc 2");
        devices.push(device("Leo's PC 2"));
        assert_eq!(unique_name(&devices, "  Leo's   PC\n", None), "Leo's PC 3");
        // A device keeps its own name.
        let own = devices[0].id.clone();
        assert_eq!(unique_name(&devices, "LEO'S PC", Some(&own)), "LEO'S PC");
        assert_eq!(unique_name(&devices, "   ", None), "Device");
        assert_eq!(tidy_name(&"x".repeat(200)).len(), 60);

        let id = device_id();
        assert!(id.starts_with("d_") && id.len() == 14, "{id}");
        assert!(id[2..].chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()));
    }
}
