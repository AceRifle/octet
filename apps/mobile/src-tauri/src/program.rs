//! What the phone's commands do, apart from Tauri: the few that are more
//! than a call into [`octet_window::Connect`] (what the app says about
//! itself, files sent to a machine, pictures fetched from one, which web
//! links are opened). Kept here so that they are tested on Windows.
//!
//! A phone runs no threads: every file and every picture belongs to a
//! machine the page names. Nothing here keeps or logs what it is handed.

use std::path::PathBuf;

use base64::Engine;
use octet_core::proto::ATTACHMENT_MOST;
use octet_window::elsewhere::{self, Pictures};
use octet_window::{Connect, NO_ENGINE};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Said when the page hands over a file by its path: a phone has no files
/// of its own a machine could be sent from; the page reads them itself.
pub const DATA_ONLY: &str = "A phone sends files as data only.";

/// The phone's name in a Connect when Android gives no model name.
pub const NO_MODEL: &str = "Phone";

/// What the app says about itself (`app_info`), in the Windows app's shape
/// with what a phone has: no home folder, no programs to sign in to here
/// (the machine that stands in tells those), and no `octet_home`.
#[derive(Serialize, Debug, PartialEq)]
pub struct AppInfo {
    /// The app's version as Android installed it (`versionName`); the
    /// program's own when Android does not say.
    pub version: String,
    pub phone: bool,
    pub home: Option<PathBuf>,
    pub providers: Vec<Value>,
    /// The name the phone gets in a Connect unless another is given.
    pub computer_name: String,
    /// `"android"` or `"ios"` on a phone build; omitted on desktop tests.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phone_os: Option<&'static str>,
}

/// The app's own words about itself, with the model name and the version
/// Android or iOS gave.
pub fn app_info(model: Option<&str>, version: Option<&str>) -> AppInfo {
    let phone_os = if cfg!(target_os = "ios") {
        Some("ios")
    } else if cfg!(target_os = "android") {
        Some("android")
    } else {
        None
    };
    AppInfo {
        version: own_version(version),
        phone: true,
        home: None,
        providers: Vec::new(),
        computer_name: phone_name(model),
        phone_os,
    }
}

/// The app's version: as Android installed it (`versionName`, what an
/// update is compared with), else the program's own.
pub fn own_version(android: Option<&str>) -> String {
    match android.map(str::trim).filter(|version| !version.is_empty()) {
        Some(version) => version.to_string(),
        None => octet_core::version().to_string(),
    }
}

/// The phone's own model name, when Android gives one; else "Phone".
pub fn phone_name(model: Option<&str>) -> String {
    let model = model.map(str::trim).unwrap_or_default();
    // (Not a name a person would call anything.)
    if model.is_empty() || model.eq_ignore_ascii_case("unknown") {
        return NO_MODEL.to_string();
    }
    octet_connect::files::tidy_name(model)
}

/// Whether the phone's browser may be asked to open `url`: the Windows
/// app's rule, web links only.
pub fn may_open(url: &str) -> Result<(), String> {
    if url.starts_with("https://") || url.starts_with("http://") || url.starts_with("mailto:") {
        Ok(())
    } else {
        Err("Octet only opens web links.".to_string())
    }
}

/// A file the page has in hand, as the Windows app takes it. On a phone
/// only a name with its data counts (`path` is refused).
#[derive(Deserialize, Clone, Debug, Default)]
pub struct AttachSource {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub path: Option<PathBuf>,
    #[serde(default)]
    pub name: Option<String>,
    /// The data, in base64.
    #[serde(default)]
    pub data: Option<String>,
}

/// Send files to `machine` to be attached to a message of a thread there:
/// their paths there, in order. How far each is goes to the page as
/// `octet:upload`.
pub async fn attach_to(
    connect: &Connect,
    machine: Option<String>,
    files: Vec<AttachSource>,
) -> Result<Vec<PathBuf>, String> {
    if files.iter().any(|source| source.path.is_some()) {
        return Err(DATA_ONLY.to_string());
    }
    let Some(to) = connect.elsewhere(machine.clone()).await? else { return Err(NO_ENGINE.to_string()) };
    // (A copy only reads: it says so itself, with its own sentence.)
    if !to.copy && !elsewhere::takes_files(&connect.capabilities(machine).await?) {
        return Err(elsewhere::too_old(&to.name));
    }
    let mut there = Vec::with_capacity(files.len());
    for (at, source) in files.into_iter().enumerate() {
        let progress = source.id.filter(|id| !id.trim().is_empty()).unwrap_or_else(|| at.to_string());
        let name = octet_core::paths::safe_file_name(source.name.as_deref().unwrap_or("pasted.png"));
        let Some(data) = source.data else { return Err(DATA_ONLY.to_string()) };
        // Four characters carry three bytes: what is too large is not unpacked.
        if data.len() as u64 > ATTACHMENT_MOST / 3 * 4 + 8 {
            return Err(elsewhere::too_large(&name));
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data.trim())
            .map_err(|_| format!("{name} did not arrive whole, so it was not sent."))?;
        there.push(elsewhere::upload(connect, &to, &progress, &name, &bytes).await?);
    }
    Ok(there)
}

/// A picture a thread on `machine` names, as a `data:` address. A phone
/// has no pictures of its own: the machine and the thread are always
/// named.
pub async fn read_image(
    connect: &Connect,
    pictures: &Pictures,
    thread: Option<String>,
    path: PathBuf,
    machine: Option<String>,
) -> Result<String, String> {
    let Some(to) = connect.elsewhere(machine).await? else { return Err(NO_ENGINE.to_string()) };
    let Some(thread) = thread.filter(|thread| !thread.trim().is_empty()) else {
        return Err(format!("{} is not a picture attached to one of your messages.", path.display()));
    };
    pictures.fetch(connect, &to, &thread, &path).await
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Arc;

    use octet_window::testing::{
        b64, done, png, scratch, status, test_options, until, Pretend, Seen, Server,
    };
    use octet_window::{Options, Phase, Reach, ThisDevice, Told};

    use super::*;
    use crate::phone::tests::Flip;
    use crate::phone::Phone;

    #[test]
    fn app_info_is_a_phones() {
        let info = serde_json::to_value(app_info(Some("Pixel 9a"), None)).unwrap();
        let keys: Vec<&str> = info.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["computer_name", "home", "phone", "providers", "version"]);
        assert_eq!(info["phone"], true);
        assert_eq!(info["home"], Value::Null);
        assert_eq!(info["providers"], serde_json::json!([]));
        assert_eq!(info["version"], octet_core::version());
        assert_eq!(info["computer_name"], "Pixel 9a");
        // No name from Android: "Phone".
        for model in [None, Some(""), Some("   "), Some("unknown")] {
            assert_eq!(app_info(model, None).computer_name, NO_MODEL, "{model:?}");
        }
        // The version is the one Android installed, when it says.
        assert_eq!(app_info(None, Some("1.5.0")).version, "1.5.0");
        assert_eq!(app_info(None, Some(" ")).version, octet_core::version());
    }

    #[test]
    fn only_web_links_are_opened() {
        for url in ["https://example.com/", "http://127.0.0.1:1/", "mailto:someone@example.com"] {
            assert!(may_open(url).is_ok(), "{url}");
        }
        for url in
            ["file:///data/data/app.octet.mobile/connect/joined.json", "intent://x", "javascript:1", ""]
        {
            assert_eq!(may_open(url).unwrap_err(), "Octet only opens web links.", "{url}");
        }
    }

    /// A phone's window on a scratch Connect: the phone's own place kept by
    /// [`Phone`] (the key store stood in for), no engine, the phone's words.
    pub(crate) fn phone_window(
        name: &str,
    ) -> (std::path::PathBuf, Arc<Phone>, Connect, Seen, tokio::task::JoinHandle<()>) {
        let root = scratch(name).root().to_path_buf();
        let phone = Arc::new(Phone::new(root.clone(), Arc::new(Flip)));
        let seen = Seen::default();
        let options = Options { this: ThisDevice::Phone, ..test_options() };
        let (connect, owner) =
            Connect::new(phone.clone(), Arc::new(octet_window::NoEngine), seen.tell(), options);
        (root, phone, connect, seen, tokio::spawn(owner))
    }

    /// Until the phone is up and reaches the machine's engine.
    async fn reached(connect: &Connect, machine: &str) {
        for _ in 0..1000 {
            let info = connect.info().await;
            if info.state == Phase::Up
                && info.machines.iter().any(|known| known.id == machine && known.reach == Reach::Up)
            {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("never happened: the machine is reached");
    }

    #[tokio::test]
    async fn the_phone_reaches_its_computers_in_its_own_words() {
        let server = Server::start("phone-hub").await;
        let machine = Pretend::join(&server, "Server").await;
        let (root, phone, connect, seen, owner) = phone_window("phone");
        let to = Some(machine.id());

        // Not joined: the phone says so, and a path is refused before anything else.
        assert_eq!(
            connect.request(status(), to.clone()).await.unwrap_err(),
            "This phone has not joined a Connect."
        );
        assert_eq!(connect.devices().await.unwrap_err(), "This phone has not joined a Connect.");
        let by_path = AttachSource { path: Some("C:/notes.txt".into()), ..AttachSource::default() };
        assert_eq!(attach_to(&connect, to.clone(), vec![by_path.clone()]).await.unwrap_err(), DATA_ONLY);

        // Joined as a device that is not a machine, under the phone's name.
        let info = connect.join(server.link(false).await, Some("Pixel 9a".into())).await.unwrap();
        let joined = info.joined.expect("joined");
        assert_eq!((joined.name.as_str(), joined.machine), ("Pixel 9a", false));
        assert!(phone.sealed_file().is_file(), "the key is kept sealed");
        assert_eq!(
            connect.join(server.link(false).await, None).await.unwrap_err(),
            "This phone is already part of a Connect. Remove it from that one first."
        );
        assert_eq!(
            connect.remove_device(joined.device.clone()).await.unwrap_err(),
            "That is this phone. To take it out of your Connect, remove it below instead."
        );
        reached(&connect, &machine.id()).await;

        // A request names a machine; without one (or with the phone's own id) there is no engine.
        assert_eq!(done(connect.request(status(), to.clone()).await), "Server did it");
        for none in [None, Some(String::new()), Some(joined.device.clone())] {
            assert_eq!(connect.request(status(), none.clone()).await.unwrap_err(), NO_ENGINE);
            assert_eq!(connect.capabilities(none).await.unwrap_err(), NO_ENGINE);
        }

        // Files: as data only, sent to the machine; the page told how far.
        let picture = png(3000);
        let sent = AttachSource {
            id: Some("f1".into()),
            name: Some("shot.png".into()),
            data: Some(b64(&picture)),
            ..AttachSource::default()
        };
        let there = attach_to(&connect, to.clone(), vec![sent.clone()]).await.unwrap();
        assert_eq!(there.len(), 1);
        assert_eq!(machine.engine().files.get(&there[0]), Some(&picture));
        assert_eq!(seen.uploads().last(), Some(&("f1".to_string(), 3000, 3000)));
        assert_eq!(
            attach_to(&connect, to.clone(), vec![sent.clone(), by_path]).await.unwrap_err(),
            DATA_ONLY
        );
        assert_eq!(attach_to(&connect, None, vec![sent]).await.unwrap_err(), NO_ENGINE);

        // Pictures: always of a machine's thread.
        let pictures = Pictures::default();
        let path = PathBuf::from("/srv/octet/attachments/garden.png");
        machine.engine().pictures.insert(path.clone(), picture.clone());
        let url = read_image(&connect, &pictures, Some("t1".into()), path.clone(), to.clone()).await.unwrap();
        assert_eq!(url, format!("data:image/png;base64,{}", b64(&picture)));
        assert_eq!(
            read_image(&connect, &pictures, Some("t1".into()), path.clone(), None).await.unwrap_err(),
            NO_ENGINE
        );
        assert!(read_image(&connect, &pictures, None, path.clone(), to.clone())
            .await
            .unwrap_err()
            .contains("is not a picture attached"));

        // Nothing of the key went to the page.
        let key = phone.opened_key().unwrap().expect("the key opens");
        let secret = key.to_text();
        for told in seen.all() {
            let text = match told {
                Told::Connect(info) => serde_json::to_string(&info).unwrap(),
                Told::Remote(said) => serde_json::to_string(&said).unwrap(),
                Told::Upload { id, .. } => id,
            };
            assert!(!text.contains(&secret), "{text}");
        }

        // Leaving: Connect forgets the phone, nothing is kept, the machine is said gone in the phone's words.
        connect.leave().await.unwrap();
        assert!(!phone.sealed_file().exists());
        until("the page was told the machine went", || !seen.disconnected(&machine.id()).is_empty()).await;
        assert_eq!(
            seen.disconnected(&machine.id()),
            ["This phone is not connected to that Connect any more."]
        );
        assert_eq!(server.device_names().await, ["Server"]);

        owner.abort();
        drop(connect);
        drop(machine);
        let _ = std::fs::remove_dir_all(root);
        server.end().await;
    }
}
