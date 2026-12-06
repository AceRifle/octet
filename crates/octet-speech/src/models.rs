//! The speech models Octet knows: a fixed list, each pinned by its checksum.
//!
//! The list is `catalog.json`, built into the program (made from Handy's
//! model catalog, MIT, as filtered by T3 Code). Nothing else is ever
//! downloaded or loaded. Every address names one exact version of a file (a
//! commit of the place it is kept), so what arrives is what was tried.

use std::collections::BTreeMap;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::UNIX_EPOCH;

use octet_core::paths::Paths;
pub use octet_core::proto::SpeechModelInfo;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// One speech model that can be downloaded.
#[derive(Debug, Deserialize)]
pub struct Model {
    pub id: String,
    /// Where it is kept on Hugging Face (`owner/name`).
    pub repo: String,
    /// The commit there that the file is taken from.
    pub revision: String,
    /// The file's name, there and on this computer.
    pub file: String,
    pub bytes: u64,
    pub sha256: String,
    pub name: String,
    /// One plain sentence for the person choosing.
    pub about: String,
    pub licence: String,
    /// The languages it writes, as short codes ("en", "sv", …).
    pub languages: Vec<String>,
    /// Whether it can work out the language from the sound.
    pub detects: bool,
    /// How many words in a hundred it gets wrong, measured per language.
    pub wrong: BTreeMap<String, f64>,
    /// How many seconds 30 seconds of speech take on a reference processor.
    pub seconds: f64,
}

impl Model {
    /// Where the file is downloaded from: one exact version of it.
    pub fn url(&self) -> String {
        format!("https://huggingface.co/{}/resolve/{}/{}", self.repo, self.revision, self.file)
    }
}

/// The list as it is written in `catalog.json`.
#[derive(Deserialize)]
struct Catalog {
    models: Vec<Model>,
}

/// Every model on the list, in the list's order.
pub fn all() -> &'static [Model] {
    static LIST: OnceLock<Vec<Model>> = OnceLock::new();
    LIST.get_or_init(|| {
        // (The list is part of the program and a test reads it: it cannot
        // be wrong in a build that passed.)
        serde_json::from_str::<Catalog>(include_str!("catalog.json"))
            .expect("the list of speech models built into Octet can be read")
            .models
    })
}

/// The model with this id, when it is on the list.
pub fn model(id: &str) -> Option<&'static Model> {
    all().iter().find(|model| model.id == id)
}

/// The language a model will write, as it is handed to the engine; `None`:
/// the engine works it out from the sound. A model with one language writes
/// that one, whatever was asked. A language the model does not know is not
/// passed on: the model works it out when it can, and otherwise writes
/// English (or, without English, its first language).
pub fn spoken(model: &Model, asked: Option<&str>) -> Option<String> {
    if let [only] = model.languages.as_slice() {
        return Some(only.clone());
    }
    let knows = |code: &str| model.languages.iter().any(|language| language == code);
    match asked {
        Some(asked) if knows(asked) => Some(asked.to_string()),
        _ if model.detects => None,
        _ if knows("en") => Some("en".into()),
        _ => model.languages.first().cloned(),
    }
}

/// Where a downloaded model is kept.
pub fn file(paths: &Paths, model: &Model) -> PathBuf {
    paths.speech_dir().join(&model.file)
}

/// Where a model is kept while it is being downloaded.
pub fn part(paths: &Paths, model: &Model) -> PathBuf {
    paths.speech_dir().join(format!("{}.part", model.file))
}

/// The note beside a model that says it was checked whole (see [`checked`]).
pub fn marker(paths: &Paths, model: &Model) -> PathBuf {
    paths.speech_dir().join(format!("{}.ok", model.file))
}

/// Whether the model's file is there, with exactly the size on the list.
/// (Its content is checked when it arrives and before it is loaded.)
pub fn downloaded(paths: &Paths, model: &Model) -> bool {
    std::fs::metadata(file(paths, model)).is_ok_and(|found| found.is_file() && found.len() == model.bytes)
}

/// How much of the model an unfinished download has fetched so far.
pub fn partly(paths: &Paths, model: &Model) -> u64 {
    std::fs::metadata(part(paths, model)).map_or(0, |found| found.len())
}

/// The model with this id, or the sentence for one Octet does not know.
pub fn known(id: &str) -> Result<&'static Model, String> {
    model(id).ok_or_else(|| format!("Octet does not know a speech model called \"{id}\"."))
}

/// The whole list, and which models are on this computer: what Settings →
/// Voice shows (the Windows app's `voice_models`; an engine's answer to
/// `Request::SpeechModels`, for a phone).
pub fn listed(paths: &Paths) -> Vec<SpeechModelInfo> {
    all()
        .iter()
        .map(|model| SpeechModelInfo {
            id: model.id.clone(),
            name: model.name.clone(),
            about: model.about.clone(),
            bytes: model.bytes,
            only: match model.languages.as_slice() {
                [only] => Some(only.clone()),
                _ => None,
            },
            licence: model.licence.clone(),
            languages: model.languages.clone(),
            detects: model.detects,
            wrong: model.wrong.clone(),
            seconds: model.seconds,
            downloaded: downloaded(paths, model),
            partly: partly(paths, model),
        })
        .collect()
}

/// Delete the model, any unfinished download of it, and the note that it
/// was checked. Nothing to delete is fine.
pub fn remove(paths: &Paths, model: &Model) -> io::Result<()> {
    for path in [file(paths, model), part(paths, model), marker(paths, model)] {
        match std::fs::remove_file(path) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
            _ => {}
        }
    }
    Ok(())
}

/// The whole file's SHA-256 matches the list. Read in chunks; never the
/// whole file in memory.
pub fn verified(file: &Path, model: &Model) -> Result<(), String> {
    let unreadable = |err: io::Error| format!("Octet could not read the file {}: {err}", file.display());
    let mut input = std::fs::File::open(file).map_err(unreadable)?;
    let mut hasher = Sha256::new();
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        match input.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => hasher.update(&chunk[..n]),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(unreadable(err)),
        }
    }
    let found: String = hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
    if found.eq_ignore_ascii_case(&model.sha256) {
        Ok(())
    } else {
        Err(format!("The file {} is not the speech model on Octet's list.", file.display()))
    }
}

/// What the note beside a checked model holds: the file as it was when its
/// checksum matched the list.
#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
struct Marker {
    bytes: u64,
    /// When the file was last changed: whole nanoseconds since 1970.
    modified: u64,
    sha256: String,
}

impl Marker {
    /// The note for the model's file as it is on disk now.
    fn of(file: &Path, model: &Model) -> Option<Self> {
        let found = std::fs::metadata(file).ok()?;
        let modified = found.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos();
        Some(Self {
            bytes: found.len(),
            modified: u64::try_from(modified).ok()?,
            sha256: model.sha256.to_ascii_lowercase(),
        })
    }
}

/// Note that the model's file, as it is now, was checked whole against the
/// list. (A note that cannot be written only means the next load checks
/// the file again.)
pub fn note_checked(paths: &Paths, model: &Model) {
    let written = Marker::of(&file(paths, model), model)
        .and_then(|marker| serde_json::to_vec(&marker).ok())
        .is_some_and(|json| std::fs::write(marker(paths, model), json).is_ok());
    if !written {
        let _ = std::fs::remove_file(marker(paths, model));
    }
}

/// The model's file is the one on the list, checked whole at most once.
///
/// Reading a whole model to check it takes seconds, so a file that passed
/// leaves a note beside it (`<file>.ok`: its size, when it was last changed,
/// the checksum). While all three still hold, the file is taken as checked;
/// anything else is checked whole again. **The limit of this**: a file
/// whose content was changed while its size and its time of change were put
/// back is not noticed. Whoever can do that can change Octet itself.
pub fn checked(paths: &Paths, model: &Model) -> Result<(), String> {
    let file = file(paths, model);
    let noted = std::fs::read(marker(paths, model))
        .ok()
        .and_then(|json| serde_json::from_slice::<Marker>(&json).ok());
    if noted.is_some() && noted == Marker::of(&file, model) {
        return Ok(());
    }
    match verified(&file, model) {
        Ok(()) => {
            note_checked(paths, model);
            Ok(())
        }
        Err(err) => {
            let _ = std::fs::remove_file(marker(paths, model));
            Err(err)
        }
    }
}

/// Things the tests of this crate share.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// A scratch Octet home that nothing else uses.
    pub fn home(name: &str) -> Paths {
        let dir = std::env::temp_dir().join(format!("octet-speech-{name}-{}", octet_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        Paths::at(dir)
    }

    pub fn sha256(bytes: &[u8]) -> String {
        Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// A small made-up model whose content is `bytes`, kept as `<id>.gguf`.
    pub fn made_up(id: &str, bytes: &[u8], languages: &[&str], detects: bool) -> &'static Model {
        Box::leak(Box::new(Model {
            id: id.to_string(),
            repo: "nobody/never-used".into(),
            revision: "0".repeat(40),
            file: format!("{id}.gguf"),
            bytes: bytes.len() as u64,
            sha256: sha256(bytes),
            name: "Made up".into(),
            about: "A model for the tests.".into(),
            licence: "mit".into(),
            languages: languages.iter().map(|language| language.to_string()).collect(),
            detects,
            wrong: BTreeMap::new(),
            seconds: 1.0,
        }))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::time::{Duration, SystemTime};

    use super::testing::*;
    use super::*;

    fn hex(text: &str, length: usize) -> bool {
        text.len() == length && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }

    /// `[a-z0-9][a-z0-9._-]*`, or with capitals too.
    fn plain(text: &str, capitals: bool) -> bool {
        let letter =
            |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || (capitals && c.is_ascii_uppercase());
        text.chars().next().is_some_and(letter) && text.chars().all(|c| letter(c) || "._-".contains(c))
    }

    #[test]
    fn the_list_built_in_is_sound() {
        let list = all();
        assert_eq!(list.len(), 58);
        let (mut ids, mut files) = (BTreeSet::new(), BTreeSet::new());
        for model in list {
            let id = &model.id;
            assert!(plain(id, false), "{id}");
            assert!(ids.insert(id.clone()), "{id} twice");
            // A file name that no path can be made of. (Windows takes
            // capitals and small letters for the same.)
            assert!(plain(&model.file, true) && model.file.ends_with(".gguf"), "{}", model.file);
            assert!(model.file.len() > ".gguf".len() && !model.file.contains(".."), "{}", model.file);
            assert!(files.insert(model.file.to_ascii_lowercase()), "{} twice", model.file);
            assert!(hex(&model.revision, 40), "{id} is not pinned to a commit");
            assert!(hex(&model.sha256, 64), "{id}");
            assert!(model.bytes > 0, "{id}");
            assert!(!model.languages.is_empty(), "{id}");
            assert!(!model.name.is_empty() && !model.about.is_empty() && !model.licence.is_empty(), "{id}");
            assert!(model.seconds > 0.0, "{id}");
            assert!(model.wrong.keys().all(|code| model.languages.contains(code)), "{id}");
            let (owner, name) = model.repo.split_once('/').expect(id);
            assert!(plain(owner, true) && plain(name, true), "{}", model.repo);
            assert_eq!(super::model(id).map(|found| &found.id), Some(id));
        }
        let ultra = super::model("parakeet-ultra").expect("Parakeet Ultra is on the list");
        assert!(ultra.languages.iter().any(|language| language == "en"));
        assert!(ultra.languages.iter().any(|language| language == "sv"));
        assert!(ultra.detects);
        assert_eq!(
            ultra.url(),
            format!(
                "https://huggingface.co/{}/resolve/{}/parakeet-ultra-Q8_0.gguf",
                ultra.repo, ultra.revision
            )
        );
        assert!(ultra.url().starts_with("https://huggingface.co/handy-computer/"));
        assert!(super::model("huge").is_none());
        assert!(super::model("").is_none());
    }

    #[test]
    fn the_language_a_model_writes() {
        // One language: that one, whatever was asked.
        let swedish = made_up("swedish", b"x", &["sv"], false);
        for asked in [None, Some("en"), Some("sv"), Some("")] {
            assert_eq!(spoken(swedish, asked).as_deref(), Some("sv"), "{asked:?}");
        }
        // One of its languages: as asked.
        let general = made_up("general", b"x", &["de", "en", "sv"], true);
        assert_eq!(spoken(general, Some("sv")).as_deref(), Some("sv"));
        assert_eq!(spoken(general, Some("de")).as_deref(), Some("de"));
        // Not asked, or asked for one it does not know: worked out, when it can.
        assert_eq!(spoken(general, None), None);
        assert_eq!(spoken(general, Some("fi")), None);
        assert_eq!(spoken(general, Some("")), None);
        // It cannot work it out: English when it knows English …
        let fixed = made_up("fixed", b"x", &["de", "en", "sv"], false);
        assert_eq!(spoken(fixed, Some("de")).as_deref(), Some("de"));
        assert_eq!(spoken(fixed, None).as_deref(), Some("en"));
        assert_eq!(spoken(fixed, Some("fi")).as_deref(), Some("en"));
        // … and its first language otherwise.
        let nordic = made_up("nordic", b"x", &["sv", "da"], false);
        assert_eq!(spoken(nordic, None).as_deref(), Some("sv"));
        assert_eq!(spoken(nordic, Some("en")).as_deref(), Some("sv"));
        assert_eq!(spoken(nordic, Some("da")).as_deref(), Some("da"));

        // On the real list: Parakeet Ultra works Swedish out or takes it;
        // Canary 1B v2 cannot work it out and writes English unless asked.
        let ultra = super::model("parakeet-ultra").unwrap();
        assert_eq!(spoken(ultra, None), None);
        assert_eq!(spoken(ultra, Some("sv")).as_deref(), Some("sv"));
        let canary = super::model("canary-1b-v2").unwrap();
        assert_eq!(spoken(canary, None).as_deref(), Some("en"));
        assert_eq!(spoken(canary, Some("sv")).as_deref(), Some("sv"));
    }

    #[test]
    fn a_file_is_checked_against_the_list() {
        let paths = home("verified");
        let content = b"not really a speech model".repeat(5000);
        let model = made_up("tiny", &content, &["en"], false);
        std::fs::create_dir_all(paths.speech_dir()).unwrap();
        let path = file(&paths, model);
        assert!(verified(&path, model).is_err(), "a missing file is not verified");

        std::fs::write(&path, &content).unwrap();
        assert_eq!(verified(&path, model), Ok(()));
        assert!(downloaded(&paths, model));

        // The same size, one byte different.
        let mut other = content.clone();
        other[100] ^= 1;
        std::fs::write(&path, &other).unwrap();
        assert!(downloaded(&paths, model), "the size alone says it is there");
        let err = verified(&path, model).unwrap_err();
        assert!(err.contains("not the speech model"), "{err}");
        let _ = std::fs::remove_dir_all(paths.root());
    }

    /// Write a model's file and give it this time of change.
    fn write_at(path: &Path, content: &[u8], changed: SystemTime) {
        std::fs::write(path, content).unwrap();
        std::fs::File::options().write(true).open(path).unwrap().set_modified(changed).unwrap();
    }

    #[test]
    fn a_file_that_was_checked_is_not_read_again_until_it_changes() {
        let paths = home("checked");
        let content = b"not really a speech model".repeat(5000);
        let model = made_up("tiny", &content, &["en"], false);
        std::fs::create_dir_all(paths.speech_dir()).unwrap();
        let (path, note) = (file(&paths, model), marker(&paths, model));
        assert_eq!(note, paths.root().join("speech").join("tiny.gguf.ok"));
        assert!(checked(&paths, model).is_err(), "a missing file is not checked");
        assert!(!note.exists());

        let then = SystemTime::now() - Duration::from_secs(3600);
        write_at(&path, &content, then);
        assert_eq!(checked(&paths, model), Ok(()));
        let written: serde_json::Value = serde_json::from_slice(&std::fs::read(&note).unwrap()).unwrap();
        assert_eq!(written["bytes"], content.len());
        assert_eq!(written["sha256"], model.sha256.as_str());
        let nanos = then.duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let noted = written["modified"].as_u64().unwrap();
        // (A file system may keep the time more coarsely than it was given.)
        assert!(nanos.abs_diff(u128::from(noted)) < 2_000_000_000, "{nanos} and {noted}");
        assert_eq!(written.as_object().unwrap().len(), 3);

        // The note saves the second reading. The proof is the accepted
        // limit: other content with the size and the time put back passes.
        let mut other = content.clone();
        other[100] ^= 1;
        write_at(&path, &other, then);
        assert!(verified(&path, model).is_err());
        assert_eq!(checked(&paths, model), Ok(()), "the file was read again");

        // Another time of change: read again, and caught. The note goes.
        write_at(&path, &other, then + Duration::from_secs(5));
        let err = checked(&paths, model).unwrap_err();
        assert!(err.contains("not the speech model"), "{err}");
        assert!(!note.exists());
        assert!(checked(&paths, model).is_err(), "and it stays caught");

        // The right content at a new time: read again, and noted again.
        write_at(&path, &content, then + Duration::from_secs(9));
        assert_eq!(checked(&paths, model), Ok(()));
        assert!(note.exists());

        // Another size: read again, and caught.
        let mut longer = content.clone();
        longer.push(0);
        write_at(&path, &longer, then + Duration::from_secs(9));
        assert!(checked(&paths, model).is_err());
        assert!(!note.exists());

        // A note that makes no sense, or is for another checksum, counts for nothing.
        write_at(&path, &other, then);
        std::fs::write(&note, b"yes").unwrap();
        assert!(checked(&paths, model).is_err());
        let wrong =
            serde_json::json!({ "bytes": content.len(), "modified": noted, "sha256": "0".repeat(64) });
        std::fs::write(&note, wrong.to_string()).unwrap();
        assert!(checked(&paths, model).is_err());
        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn files_are_found_measured_and_removed() {
        let paths = home("files");
        let model = made_up("tiny", b"0123456789", &["en"], false);
        assert_eq!(file(&paths, model), paths.root().join("speech").join("tiny.gguf"));
        assert_eq!(part(&paths, model), paths.root().join("speech").join("tiny.gguf.part"));
        assert!(!downloaded(&paths, model));
        assert_eq!(partly(&paths, model), 0);
        remove(&paths, model).expect("nothing to remove is fine");

        std::fs::create_dir_all(paths.speech_dir()).unwrap();
        std::fs::write(part(&paths, model), b"0123").unwrap();
        assert_eq!(partly(&paths, model), 4);
        std::fs::write(file(&paths, model), b"012345678").unwrap();
        assert!(!downloaded(&paths, model), "a file of another size is not the model");
        std::fs::write(file(&paths, model), b"0123456789").unwrap();
        assert!(downloaded(&paths, model));
        assert_eq!(checked(&paths, model), Ok(()));
        assert!(marker(&paths, model).exists());

        remove(&paths, model).unwrap();
        assert!(!file(&paths, model).exists() && !part(&paths, model).exists());
        assert!(!marker(&paths, model).exists(), "the note goes with the model");
        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn the_list_says_what_is_on_this_computer() {
        let paths = home("listed");
        let list = listed(&paths);
        // The whole list, in its order.
        let ids: Vec<&str> = list.iter().map(|model| model.id.as_str()).collect();
        let every: Vec<&str> = all().iter().map(|model| model.id.as_str()).collect();
        assert_eq!(ids, every);
        assert!(list.iter().all(|model| !model.downloaded && model.partly == 0));
        let at = |id: &str| ids.iter().position(|found| *found == id).expect(id);
        let (ultra, english) = (at("parakeet-ultra"), at("parakeet-unified-en-0.6b"));

        // An unfinished download is counted; a file of the wrong size is not the model.
        std::fs::create_dir_all(paths.speech_dir()).unwrap();
        let model = model("parakeet-ultra").unwrap();
        std::fs::write(part(&paths, model), [0u8; 10]).unwrap();
        std::fs::write(file(&paths, model), [0u8; 10]).unwrap();
        let list = listed(&paths);
        assert_eq!((list[ultra].downloaded, list[ultra].partly), (false, 10));

        // A model for several languages, as a page gets it.
        let written = serde_json::to_value(&list[ultra]).unwrap();
        assert_eq!(written["id"], "parakeet-ultra");
        assert_eq!(written["name"], "Parakeet Ultra");
        assert_eq!(written["only"], serde_json::Value::Null);
        assert_eq!(written["downloaded"], false);
        assert_eq!(written["partly"], 10);
        assert_eq!(written["bytes"], model.bytes);
        assert_eq!(written["detects"], true);
        assert_eq!(written["licence"], model.licence.as_str());
        assert_eq!(written["seconds"], model.seconds);
        assert_eq!(written["wrong"]["sv"], model.wrong["sv"]);
        let languages: Vec<&str> =
            written["languages"].as_array().unwrap().iter().map(|code| code.as_str().unwrap()).collect();
        assert!(languages.contains(&"en") && languages.contains(&"sv"), "{languages:?}");
        assert!(written["about"].as_str().is_some_and(|about| !about.is_empty()));
        assert_eq!(written.as_object().unwrap().len(), 12);

        // A model for one language says which.
        let written = serde_json::to_value(&list[english]).unwrap();
        assert_eq!(written["only"], "en");
        assert_eq!(written["languages"], serde_json::json!(["en"]));
        assert_eq!(written["detects"], false);
        assert_eq!(written["partly"], 0);

        assert_eq!(known("huge").unwrap_err(), "Octet does not know a speech model called \"huge\".");
        assert!(known("canary-1b-v2").is_ok());
        let _ = std::fs::remove_dir_all(paths.root());
    }
}
