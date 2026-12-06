//! Secrets Octet keeps for you.
//!
//! Seven kinds: an optional GitHub token for update checks (when configured
//! via CLI), the API keys of API-key accounts, the
//! tokens of GitHub accounts the person pasted (by the account's id), the
//! keys of Octet Connect (this computer's own private key, the hub's on
//! the computer that runs it, and the network key the person's machines
//! seal shared secrets with), the SSH keys of a project's servers (by
//! the server's id; locked with a passphrase wherever the store is files,
//! see [`store_is_files`], and only ever used inside the engine), the
//! values of the person's named secrets (by name, in one of two places
//! each, see [`Slot`]; sealed with the secrets' lock wherever the store is
//! files, see [`crate::secret_lock`]), and that lock itself. On
//! Windows they live in the Credential Manager; on Linux in files only you
//! can read. They are never written to Octet's database, never sent through
//! the engine and never logged: whoever needs one reads it here, by name.

use anyhow::Result;
use octet_core::paths::Paths;

const UPDATE_TOKEN_ENV: &str = "OCTET_UPDATE_TOKEN";
/// `OCTET_API_KEY_<ACCOUNT ID>` gives an account's key without storing it
/// (for servers and for tests).
const API_KEY_ENV: &str = "OCTET_API_KEY_";
/// Set to `file` to keep secrets in files under Octet's home on every
/// system (tests use it so that nothing touches the Credential Manager).
#[cfg_attr(not(windows), allow(dead_code))]
const STORE_ENV: &str = "OCTET_SECRET_STORE";

/// The update token, if one has been stored (or given in the environment).
pub fn update_token(paths: &Paths) -> Option<String> {
    if let Some(token) = std::env::var(UPDATE_TOKEN_ENV).ok().filter(|token| !token.trim().is_empty()) {
        return Some(token.trim().to_string());
    }
    store::read(paths, &Secret::UpdateToken).filter(|token| !token.is_empty())
}

pub fn set_update_token(paths: &Paths, token: &str) -> Result<()> {
    store::write(paths, &Secret::UpdateToken, token.trim())
}

pub fn clear_update_token(paths: &Paths) -> Result<()> {
    store::clear(paths, &Secret::UpdateToken)
}

/// The environment variable that can carry this account's key: the id in
/// upper case, with anything that is not a letter or digit as `_`.
pub fn api_key_env(account_id: &str) -> String {
    let id: String = account_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' })
        .collect();
    format!("{API_KEY_ENV}{id}")
}

/// The API key of an account: from the environment first, then from where
/// Octet stored it. `None` when there is none.
pub fn api_key(paths: &Paths, account_id: &str) -> Option<String> {
    if let Some(key) = std::env::var(api_key_env(account_id)).ok().filter(|key| !key.trim().is_empty()) {
        return Some(key.trim().to_string());
    }
    store::read(paths, &Secret::ApiKey(account_id))
        .map(|key| key.trim().to_string())
        .filter(|key| !key.is_empty())
}

/// Whether this account's key is given by the environment
/// (`OCTET_API_KEY_…`) rather than kept by Octet.
pub fn api_key_in_env(account_id: &str) -> bool {
    std::env::var(api_key_env(account_id)).is_ok_and(|key| !key.trim().is_empty())
}

/// The API key Octet itself keeps for an account: what is in the key
/// store, whatever the environment says. `None` when there is none (or it
/// cannot be read just now).
pub fn kept_api_key(paths: &Paths, account_id: &str) -> Option<String> {
    store::read(paths, &Secret::ApiKey(account_id))
        .map(|key| key.trim().to_string())
        .filter(|key| !key.is_empty())
}

pub fn set_api_key(paths: &Paths, account_id: &str, key: &str) -> Result<()> {
    store::write(paths, &Secret::ApiKey(account_id), key.trim())
}

pub fn clear_api_key(paths: &Paths, account_id: &str) -> Result<()> {
    store::clear(paths, &Secret::ApiKey(account_id))
}

/// The token of a GitHub account of kind `token` (one the person pasted),
/// by the account's id. `None` when there is none.
pub fn github_token(paths: &Paths, account_id: &str) -> Option<String> {
    store::read(paths, &Secret::GithubToken(account_id))
        .map(|token| token.trim().to_string())
        .filter(|token| !token.is_empty())
}

pub fn set_github_token(paths: &Paths, account_id: &str, token: &str) -> Result<()> {
    store::write(paths, &Secret::GithubToken(account_id), token.trim())
}

pub fn clear_github_token(paths: &Paths, account_id: &str) -> Result<()> {
    store::clear(paths, &Secret::GithubToken(account_id))
}

/// The keys of Octet Connect: `"device"` is this computer's own private
/// key (made when it joins), `"hub"` is the hub's (on the computer that
/// runs it), `"network"` is the key the person's machines seal shared
/// secrets with (handed to a machine by another one; see
/// [`crate::sealed`]). Any other name is refused.
const CONNECT_KEYS: [&str; 3] = ["device", "hub", "network"];

fn connect_secret(which: &str) -> Option<Secret<'static>> {
    CONNECT_KEYS.iter().find(|name| **name == which).map(|name| Secret::ConnectKey(name))
}

/// A key of Octet Connect (`which`: `"device"`, `"hub"` or `"network"`),
/// as the text it was kept as. `None` when there is none.
pub fn connect_key(paths: &Paths, which: &str) -> Option<String> {
    store::read(paths, &connect_secret(which)?)
        .map(|key| key.trim().to_string())
        .filter(|key| !key.is_empty())
}

/// Like [`connect_key`], but a key store that cannot be read is an `Err`,
/// told apart from "there is none" (`Ok(None)`). Whoever would make a new
/// key when there is none must not make one when the store merely failed.
pub fn connect_key_checked(paths: &Paths, which: &str) -> Result<Option<String>> {
    let Some(secret) = connect_secret(which) else {
        anyhow::bail!("Octet Connect has no key called {which}.");
    };
    Ok(store::read_checked(paths, &secret)?.map(|key| key.trim().to_string()).filter(|key| !key.is_empty()))
}

pub fn set_connect_key(paths: &Paths, which: &str, key: &str) -> Result<()> {
    let Some(secret) = connect_secret(which) else {
        anyhow::bail!("Octet Connect has no key called {which}.");
    };
    store::write(paths, &secret, key.trim())
}

pub fn clear_connect_key(paths: &Paths, which: &str) -> Result<()> {
    match connect_secret(which) {
        Some(secret) => store::clear(paths, &secret),
        None => Ok(()),
    }
}

/// Whether this computer's key store is plain files under Octet's home (on
/// Linux, and anywhere with `OCTET_SECRET_STORE=file`): an AI program run as
/// the same user could read them, so a project server's key must be locked
/// with a passphrase there (see [`crate::server_key`]).
///
/// A debug build (the tests) also takes `OCTET_SECRET_STORE=file-as-system`:
/// files, told apart as a system store, so that what Windows' own store
/// allows can be tried without touching the real one. A release build takes
/// it as plain `file` (files, and told so): it never relaxes anything there,
/// and never falls through to the system's store either.
pub fn store_is_files() -> bool {
    if as_system() {
        return false;
    }
    cfg!(not(windows)) || files_asked()
}

/// `OCTET_SECRET_STORE` is `file` or `file-as-system`: the store is files.
fn files_asked() -> bool {
    std::env::var(STORE_ENV).is_ok_and(|value| {
        let value = value.trim();
        value.eq_ignore_ascii_case("file") || value.eq_ignore_ascii_case("file-as-system")
    })
}

/// `OCTET_SECRET_STORE=file-as-system`, in a debug build only.
fn as_system() -> bool {
    cfg!(debug_assertions)
        && std::env::var(STORE_ENV).is_ok_and(|value| value.trim().eq_ignore_ascii_case("file-as-system"))
}

/// The most characters one entry of a server's key holds: Windows' store
/// keeps at most 1280 (2560 bytes of UTF-16), and a locked ECDSA P-521 key
/// comes close, so a key is kept in as many entries as it needs.
const SERVER_KEY_PIECE: usize = 1000;
/// The most entries one server's key may take (room to spare: the keys
/// Octet takes need two at most).
const SERVER_KEY_PIECES: usize = 16;

/// The private key of a project's server (by the server's id), as it was
/// kept: OpenSSH's own text, locked with a passphrase or not. `Ok(None)`:
/// there is none. Only the engine (to use it) and the command or window
/// that wrote it (to check it) read it.
pub fn server_key(paths: &Paths, id: &str) -> Result<Option<String>> {
    pieces::read(SERVER_KEY_PIECES, |part| store::read_checked(paths, &Secret::ServerKey(id, part)))
}

pub fn set_server_key(paths: &Paths, id: &str, key: &str) -> Result<()> {
    // What an earlier key of the same id left in more entries goes first.
    clear_server_key(paths, id)?;
    pieces::write(key, SERVER_KEY_PIECE, SERVER_KEY_PIECES, |part, value| {
        store::write(paths, &Secret::ServerKey(id, part), value)
    })
}

pub fn clear_server_key(paths: &Paths, id: &str) -> Result<()> {
    pieces::clear(
        SERVER_KEY_PIECES,
        |part| store::read_checked(paths, &Secret::ServerKey(id, part)),
        |part| store::clear(paths, &Secret::ServerKey(id, part)),
    )
}

// ───────────────────────── named secrets ─────────────────────────

/// One of two places each named secret (and the secrets' lock) has in the
/// store: a new value is written into the place not in use, and only then
/// does the engine's list name it, so a change stopped half-way never
/// spoils the value in use. The engine's list says which place is in use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Slot {
    A,
    B,
}

impl Slot {
    /// The other place.
    pub fn other(self) -> Slot {
        match self {
            Slot::A => Slot::B,
            Slot::B => Slot::A,
        }
    }

    fn letter(self) -> char {
        match self {
            Slot::A => 'a',
            Slot::B => 'b',
        }
    }
}

/// The longest a secret's name may be.
pub const SECRET_NAME_MAX: usize = 63;
/// The fewest characters a secret's value may have: a shorter one cannot be
/// kept out of what a command prints.
pub const SECRET_VALUE_MIN: usize = 8;
/// The most bytes a secret's value may have (14 KiB): what Windows' store
/// holds in [`SECRET_PIECES`] entries once sealed (see [`SECRET_PIECE`]),
/// rounded down. The files store holds the same, so that a value kept
/// without a lock can always be sealed later.
pub const SECRET_VALUE_MAX: usize = 14 * 1024;
/// The most characters one entry of a secret holds: Windows' store keeps
/// at most 1280 (2560 bytes of UTF-16) in one entry, and the first entry
/// also carries `<count>:`.
const SECRET_PIECE: usize = 1200;
/// The most entries one secret's value may take.
const SECRET_PIECES: usize = 16;

const NAME_RULE: &str =
    "A secret's name is 1 to 63 lower-case letters, digits and dashes, starting with a letter or digit.";

/// Whether a name can be a secret's: 1 to [`SECRET_NAME_MAX`] lower-case
/// letters, digits and `-`, starting with a letter or digit.
pub fn check_secret_name(name: &str) -> Result<()> {
    let fits = !name.is_empty()
        && name.len() <= SECRET_NAME_MAX
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !name.starts_with('-');
    if !fits {
        anyhow::bail!(NAME_RULE);
    }
    Ok(())
}

/// Whether a value can be kept: at least [`SECRET_VALUE_MIN`] characters,
/// at most [`SECRET_VALUE_MAX`] bytes.
pub fn check_secret_value(value: &str) -> Result<()> {
    if value.chars().count() < SECRET_VALUE_MIN {
        anyhow::bail!(
            "A secret's value needs at least {SECRET_VALUE_MIN} characters: a shorter one cannot be kept out of what a command prints."
        );
    }
    if value.len() > SECRET_VALUE_MAX {
        anyhow::bail!("A secret's value can be at most 14 KB.");
    }
    Ok(())
}

/// The text kept for a named secret in one place (see
/// [`crate::secret_lock`] for its forms). `Ok(None)`: there is none.
pub fn named_secret(paths: &Paths, name: &str, slot: Slot) -> Result<Option<String>> {
    check_secret_name(name)?;
    pieces::read(SECRET_PIECES, |part| store::read_checked(paths, &Secret::Named(name, slot, part)))
}

/// Keep the text of a named secret in one place (what was there goes).
pub fn set_named_secret(paths: &Paths, name: &str, slot: Slot, text: &str) -> Result<()> {
    check_secret_name(name)?;
    if text.chars().count() > SECRET_PIECE * SECRET_PIECES {
        anyhow::bail!("A secret's value can be at most 14 KB.");
    }
    clear_named_secret(paths, name, slot)?;
    pieces::write(text, SECRET_PIECE, SECRET_PIECES, |part, piece| {
        store::write(paths, &Secret::Named(name, slot, part), piece)
    })
}

pub fn clear_named_secret(paths: &Paths, name: &str, slot: Slot) -> Result<()> {
    check_secret_name(name)?;
    pieces::clear(
        SECRET_PIECES,
        |part| store::read_checked(paths, &Secret::Named(name, slot, part)),
        |part| store::clear(paths, &Secret::Named(name, slot, part)),
    )
}

/// The secrets' lock (the data key, wrapped) in one place. `Ok(None)`:
/// there is none there.
pub fn secrets_lock(paths: &Paths, slot: Slot) -> Result<Option<String>> {
    store::read_checked(paths, &Secret::SecretsLock(slot))
}

pub fn set_secrets_lock(paths: &Paths, slot: Slot, text: &str) -> Result<()> {
    store::write(paths, &Secret::SecretsLock(slot), text.trim())
}

pub fn clear_secrets_lock(paths: &Paths, slot: Slot) -> Result<()> {
    store::clear(paths, &Secret::SecretsLock(slot))
}

/// A value kept in several entries: the first says how many there are
/// (`<count>:<first piece>`), the others hold the rest in order.
mod pieces {
    use anyhow::{bail, Result};

    pub fn write(
        value: &str,
        size: usize,
        most: usize,
        mut put: impl FnMut(usize, &str) -> Result<()>,
    ) -> Result<()> {
        let chars: Vec<char> = value.chars().collect();
        let parts: Vec<String> = chars.chunks(size.max(1)).map(|chunk| chunk.iter().collect()).collect();
        let count = parts.len().max(1);
        if count > most {
            bail!("That key is too long to keep.");
        }
        // The rest first, so that a first entry never names pieces that are
        // not there yet.
        for (part, piece) in parts.iter().enumerate().skip(1) {
            put(part, piece)?;
        }
        put(0, &format!("{count}:{}", parts.first().map(String::as_str).unwrap_or("")))
    }

    pub fn read(most: usize, mut get: impl FnMut(usize) -> Result<Option<String>>) -> Result<Option<String>> {
        let Some(first) = get(0)? else { return Ok(None) };
        let Some((count, piece)) = first.split_once(':') else { bail!("A kept key is damaged.") };
        let count: usize = count.parse().map_err(|_| anyhow::anyhow!("A kept key is damaged."))?;
        if count == 0 || count > most {
            bail!("A kept key is damaged.");
        }
        let mut value = piece.to_string();
        for part in 1..count {
            match get(part)? {
                Some(piece) => value.push_str(&piece),
                None => bail!("A kept key is missing a part."),
            }
        }
        Ok(Some(value))
    }

    pub fn clear(
        most: usize,
        get: impl FnMut(usize) -> Result<Option<String>>,
        mut remove: impl FnMut(usize) -> Result<()>,
    ) -> Result<()> {
        // However many there were: a damaged first entry still goes with
        // every piece that could be there.
        let _ = read(most, get);
        for part in (0..most).rev() {
            remove(part)?;
        }
        Ok(())
    }
}

/// One thing kept in the store.
enum Secret<'a> {
    UpdateToken,
    ApiKey(&'a str),
    ConnectKey(&'a str),
    GithubToken(&'a str),
    /// One entry of a project server's key: the server's id, and which entry.
    ServerKey(&'a str, usize),
    /// One entry of a named secret's value: its name, its place, and which
    /// entry.
    Named(&'a str, Slot, usize),
    /// The secrets' lock, in one of its places.
    SecretsLock(Slot),
}

/// A name safe to use in a file name, whatever the id looks like.
fn safe(id: &str) -> String {
    id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect()
}

/// Secrets as files under Octet's home: the way of keeping them on Linux,
/// and on any system when `OCTET_SECRET_STORE=file`.
mod files {
    use super::*;
    use std::io::Write;
    use std::path::PathBuf;

    pub(super) fn file(paths: &Paths, secret: &Secret) -> PathBuf {
        match secret {
            Secret::UpdateToken => paths.root().join("update-token"),
            Secret::ApiKey(id) => paths.root().join("keys").join(safe(id)),
            // Account ids never start with a dot, so these cannot meet one.
            Secret::ConnectKey(which) => paths.root().join("keys").join(format!(".connect-{}", safe(which))),
            Secret::GithubToken(id) => paths.root().join("keys").join(format!(".github-{}", safe(id))),
            Secret::ServerKey(id, 0) => paths.root().join("keys").join(format!(".server-{}", safe(id))),
            Secret::ServerKey(id, part) => {
                paths.root().join("keys").join(format!(".server-{}.{part}", safe(id)))
            }
            // A name has no dot, so `.secret-<name>.<place>` cannot meet
            // another name's, nor `.secrets-lock.<place>`.
            Secret::Named(name, slot, 0) => {
                paths.root().join("keys").join(format!(".secret-{}.{}", safe(name), slot.letter()))
            }
            Secret::Named(name, slot, part) => {
                paths.root().join("keys").join(format!(".secret-{}.{}.{part}", safe(name), slot.letter()))
            }
            Secret::SecretsLock(slot) => {
                paths.root().join("keys").join(format!(".secrets-lock.{}", slot.letter()))
            }
        }
    }

    pub fn read(paths: &Paths, secret: &Secret) -> Option<String> {
        std::fs::read_to_string(file(paths, secret)).ok().map(|text| text.trim().to_string())
    }

    /// `Ok(None)`: there is none; `Err`: it could not be read.
    pub fn read_checked(paths: &Paths, secret: &Secret) -> Result<Option<String>> {
        match std::fs::read_to_string(file(paths, secret)) {
            Ok(text) => Ok(Some(text.trim().to_string())),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    pub fn write(paths: &Paths, secret: &Secret, value: &str) -> Result<()> {
        let file = file(paths, secret);
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
            #[cfg(unix)]
            if dir != paths.root() {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
            }
        }
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(&file)?.write_all(value.as_bytes())?;
        Ok(())
    }

    pub fn clear(paths: &Paths, secret: &Secret) -> Result<()> {
        match std::fs::remove_file(file(paths, secret)) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err.into()),
        }
    }
}

#[cfg(windows)]
mod store {
    use super::*;

    fn in_files() -> bool {
        files_asked()
    }

    fn entry(paths: &Paths, secret: &Secret) -> Result<keyring::Entry> {
        // One entry per Octet home, so a test home never touches the real one.
        let user = match secret {
            Secret::UpdateToken => format!("update-token:{}", paths.root().display()),
            Secret::ApiKey(id) => format!("api-key:{}:{}", paths.root().display(), safe(id)),
            Secret::ConnectKey(which) => format!("connect-key:{}:{}", paths.root().display(), safe(which)),
            Secret::GithubToken(id) => format!("github-token:{}:{}", paths.root().display(), safe(id)),
            Secret::ServerKey(id, 0) => format!("server-key:{}:{}", paths.root().display(), safe(id)),
            Secret::ServerKey(id, part) => {
                format!("server-key:{}:{}:{part}", paths.root().display(), safe(id))
            }
            Secret::Named(name, slot, 0) => {
                format!("secret:{}:{}:{}", paths.root().display(), safe(name), slot.letter())
            }
            Secret::Named(name, slot, part) => {
                format!("secret:{}:{}:{}:{part}", paths.root().display(), safe(name), slot.letter())
            }
            Secret::SecretsLock(slot) => format!("secrets-lock:{}:{}", paths.root().display(), slot.letter()),
        };
        Ok(keyring::Entry::new("octet", &user)?)
    }

    pub fn read(paths: &Paths, secret: &Secret) -> Option<String> {
        if in_files() {
            return files::read(paths, secret);
        }
        entry(paths, secret).ok()?.get_password().ok()
    }

    pub fn read_checked(paths: &Paths, secret: &Secret) -> Result<Option<String>> {
        if in_files() {
            return files::read_checked(paths, secret);
        }
        match entry(paths, secret)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    pub fn write(paths: &Paths, secret: &Secret, value: &str) -> Result<()> {
        if in_files() {
            return files::write(paths, secret, value);
        }
        Ok(entry(paths, secret)?.set_password(value)?)
    }

    pub fn clear(paths: &Paths, secret: &Secret) -> Result<()> {
        if in_files() {
            return files::clear(paths, secret);
        }
        match entry(paths, secret)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(err.into()),
        }
    }
}

#[cfg(not(windows))]
mod store {
    pub use super::files::{clear, read, read_checked, write};
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> Paths {
        let root = std::env::temp_dir().join(format!("octet-secrets-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        Paths::at(root)
    }

    /// The fence of `.cargo/config.toml`: every test cargo runs keeps its
    /// secrets in files, never in the system's key store (the Windows
    /// Credential Manager). Checked before anything is written, so that a
    /// broken fence fails here without touching the real store.
    #[test]
    fn under_cargo_the_store_is_files_never_the_systems() {
        assert!(
            files_asked() && !as_system(),
            "OCTET_SECRET_STORE is {:?}: `.cargo/config.toml` must give every test `file`",
            std::env::var(STORE_ENV)
        );
        assert!(store_is_files());
        // And the public functions do keep a secret in a file of the home.
        let paths = scratch("fence");
        set_github_token(&paths, "fence-check", "not-a-real-token").unwrap();
        assert!(paths.root().join("keys").join(".github-fence-check").is_file());
        assert_eq!(github_token(&paths, "fence-check").as_deref(), Some("not-a-real-token"));
        clear_github_token(&paths, "fence-check").unwrap();
        assert!(!paths.root().join("keys").join(".github-fence-check").exists());
    }

    #[test]
    fn the_environment_names_follow_the_account_id() {
        assert_eq!(api_key_env("acct-work"), "OCTET_API_KEY_ACCT_WORK");
        assert_eq!(api_key_env("0198aBc"), "OCTET_API_KEY_0198ABC");
    }

    #[test]
    fn a_key_in_the_environment_comes_first() {
        let paths = scratch("env");
        // A name no other test uses: the environment is shared.
        std::env::set_var(api_key_env("env-first-account"), "  sk-from-env  ");
        assert_eq!(api_key(&paths, "env-first-account").as_deref(), Some("sk-from-env"));
        assert_eq!(api_key(&paths, "another-account"), None);
        std::env::remove_var(api_key_env("env-first-account"));
    }

    /// The file store, which is the store on Linux. (Driven directly: the
    /// tests never write to the Credential Manager.)
    #[test]
    fn keys_are_kept_in_files_of_their_own() {
        let paths = scratch("files");
        let work = Secret::ApiKey("acct/../work");
        assert_eq!(files::read(&paths, &work), None);
        files::write(&paths, &work, "sk-one").unwrap();
        files::write(&paths, &Secret::ApiKey("home"), "sk-two").unwrap();
        assert_eq!(files::read(&paths, &work).as_deref(), Some("sk-one"));
        assert_eq!(files::read(&paths, &Secret::ApiKey("home")).as_deref(), Some("sk-two"));
        // An id cannot name a file outside the folder for keys.
        assert!(paths.root().join("keys").join("acct____work").is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode =
                std::fs::metadata(paths.root().join("keys").join("home")).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        files::write(&paths, &work, "sk-newer").unwrap();
        assert_eq!(files::read(&paths, &work).as_deref(), Some("sk-newer"));
        files::clear(&paths, &work).unwrap();
        files::clear(&paths, &work).unwrap();
        assert_eq!(files::read(&paths, &work), None);
        assert_eq!(files::read(&paths, &Secret::ApiKey("home")).as_deref(), Some("sk-two"));
        // Connect's two private keys live beside them, each in its own file,
        // and no account id can name one of them.
        let device = Secret::ConnectKey("device");
        assert_eq!(files::read(&paths, &device), None);
        files::write(&paths, &device, "key-of-this-computer").unwrap();
        files::write(&paths, &Secret::ConnectKey("hub"), "key-of-the-hub").unwrap();
        assert_eq!(files::read(&paths, &device).as_deref(), Some("key-of-this-computer"));
        assert_eq!(files::read(&paths, &Secret::ConnectKey("hub")).as_deref(), Some("key-of-the-hub"));
        assert!(paths.root().join("keys").join(".connect-device").is_file());
        assert_eq!(files::read(&paths, &Secret::ApiKey(".connect-device")), None);
        assert_eq!(files::read(&paths, &Secret::ApiKey("home")).as_deref(), Some("sk-two"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(paths.root().join("keys").join(".connect-hub"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        files::clear(&paths, &device).unwrap();
        files::clear(&paths, &device).unwrap();
        assert_eq!(files::read(&paths, &device), None);
        assert_eq!(files::read(&paths, &Secret::ConnectKey("hub")).as_deref(), Some("key-of-the-hub"));
        // Only the three names exist. The network key has a file of its own.
        assert!(connect_secret("device").is_some() && connect_secret("hub").is_some());
        let network = connect_secret("network").unwrap();
        files::write(&paths, &network, "k1.abcd").unwrap();
        assert!(paths.root().join("keys").join(".connect-network").is_file());
        assert_eq!(files::read(&paths, &network).as_deref(), Some("k1.abcd"));
        assert_eq!(files::read(&paths, &Secret::ConnectKey("hub")).as_deref(), Some("key-of-the-hub"));
        assert_eq!(files::read_checked(&paths, &network).unwrap().as_deref(), Some("k1.abcd"));
        files::clear(&paths, &network).unwrap();
        assert_eq!(files::read_checked(&paths, &network).unwrap(), None, "none is not a failure");
        // A store that cannot be read is told apart from one that has none.
        std::fs::create_dir_all(paths.root().join("keys").join(".connect-network")).unwrap();
        assert!(files::read_checked(&paths, &network).is_err());
        assert_eq!(files::read(&paths, &network), None);
        std::fs::remove_dir(paths.root().join("keys").join(".connect-network")).unwrap();
        assert!(connect_secret("other").is_none());
        assert!(set_connect_key(&paths, "other", "x").is_err());
        assert_eq!(connect_key(&paths, "other"), None);
        // The update token has its own place, as before.
        files::write(&paths, &Secret::UpdateToken, "ghp_x").unwrap();
        assert!(paths.root().join("update-token").is_file());
        // A GitHub account's token has a file of its own, which neither an
        // API-key account of the same id nor a Connect key can name.
        // (Through `files` only: the public functions would reach this
        // computer's own key store, which a test must never touch.)
        let github = Secret::GithubToken("home");
        files::write(&paths, &github, "ghp_github").unwrap();
        assert!(paths.root().join("keys").join(".github-home").is_file());
        assert_eq!(files::read(&paths, &github).as_deref(), Some("ghp_github"));
        assert_eq!(files::read(&paths, &Secret::ApiKey("home")).as_deref(), Some("sk-two"));
        files::clear(&paths, &github).unwrap();
        files::clear(&paths, &github).unwrap();
        assert_eq!(files::read(&paths, &github), None);
        assert_eq!(files::read(&paths, &Secret::ApiKey("home")).as_deref(), Some("sk-two"));
        let _ = std::fs::remove_dir_all(paths.root());
    }

    /// A server's key, kept in pieces the way Windows' store needs them, but
    /// through `files` with a scratch home: the public functions would reach
    /// this computer's own key store, which a test must never touch.
    #[test]
    fn a_server_key_is_kept_in_as_many_pieces_as_it_needs() {
        let paths = scratch("server-keys");
        let read = |id: &str, most| {
            pieces::read(most, |part| files::read_checked(&paths, &Secret::ServerKey(id, part)))
        };
        let write = |id: &str, value: &str, size, most| {
            pieces::write(value, size, most, |part, piece| {
                files::write(&paths, &Secret::ServerKey(id, part), piece)
            })
        };
        let clear = |id: &str, most| {
            pieces::clear(
                most,
                |part| files::read_checked(&paths, &Secret::ServerKey(id, part)),
                |part| files::clear(&paths, &Secret::ServerKey(id, part)),
            )
        };
        assert_eq!(read("s1", 16).unwrap(), None);
        // A long key: four pieces of ten characters (the last shorter).
        let long = "-----BEGIN OPENSSH PRIVATE KEY-----abcdef";
        write("s1", long, 12, 16).unwrap();
        assert_eq!(read("s1", 16).unwrap().as_deref(), Some(long));
        assert!(paths.root().join("keys").join(".server-s1").is_file());
        assert!(paths.root().join("keys").join(".server-s1.3").is_file());
        assert!(!paths.root().join("keys").join(".server-s1.4").exists());
        // A short one in one entry; another server's key beside it.
        write("s2", "short", 12, 16).unwrap();
        assert_eq!(read("s2", 16).unwrap().as_deref(), Some("short"));
        assert_eq!(std::fs::read_to_string(paths.root().join("keys").join(".server-s2")).unwrap(), "1:short");
        // Too many pieces is refused, and nothing is written.
        assert!(write("s3", long, 2, 16).is_err());
        assert_eq!(read("s3", 16).unwrap(), None);
        // A missing piece, or a damaged first entry, is a failure, not "none".
        std::fs::remove_file(paths.root().join("keys").join(".server-s1.2")).unwrap();
        assert!(read("s1", 16).is_err());
        std::fs::write(paths.root().join("keys").join(".server-s2"), "x").unwrap();
        assert!(read("s2", 16).is_err());
        // Clearing takes every piece, whatever is left of the first.
        clear("s1", 16).unwrap();
        clear("s2", 16).unwrap();
        clear("s2", 16).unwrap();
        let left: Vec<String> = std::fs::read_dir(paths.root().join("keys"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(left.is_empty(), "{left:?}");
        // Neither an account nor a GitHub token can name one of them.
        assert_ne!(
            files::file(&paths, &Secret::ApiKey(".server-s1")),
            files::file(&paths, &Secret::ServerKey("s1", 0))
        );
        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn a_secrets_name_is_lower_case_letters_digits_and_dashes() {
        for good in ["a", "raca-octet-ssh", "0day", "x-1-2", &"a".repeat(63)] {
            assert!(check_secret_name(good).is_ok(), "{good}");
        }
        for bad in ["", "-x", "Raca", "with space", "under_score", "dot.ted", "ünï", "a/b", &"a".repeat(64)]
        {
            assert_eq!(check_secret_name(bad).unwrap_err().to_string(), NAME_RULE, "{bad}");
        }
    }

    #[test]
    fn a_secrets_value_has_eight_characters_and_at_most_14_kb() {
        assert!(check_secret_value("12345678").is_ok());
        assert!(check_secret_value("ééééééé\n").is_ok(), "characters, not bytes, are counted at the low end");
        let short = check_secret_value("1234567").unwrap_err().to_string();
        assert!(short.starts_with("A secret's value needs at least 8 characters"), "{short}");
        assert!(check_secret_value("").is_err());
        assert!(check_secret_value(&"x".repeat(SECRET_VALUE_MAX)).is_ok());
        assert_eq!(
            check_secret_value(&"x".repeat(SECRET_VALUE_MAX + 1)).unwrap_err().to_string(),
            "A secret's value can be at most 14 KB."
        );
        // The largest value, sealed, fits the pieces, and the first piece
        // (with its count) fits one entry of Windows' store (1280 characters).
        let sealed =
            crate::secret_lock::seal(&crate::secret_lock::DataKey::new(), "x", &"x".repeat(SECRET_VALUE_MAX))
                .unwrap();
        assert_eq!(sealed.len(), crate::secret_lock::sealed_len(SECRET_VALUE_MAX));
        assert!(sealed.len() <= SECRET_PIECE * SECRET_PIECES, "{}", sealed.len());
        assert!(format!("{SECRET_PIECES}:").len() + SECRET_PIECE <= 1280);
        // 14 KiB is the largest round figure that fits: a few bytes more
        // would not.
        assert!(crate::secret_lock::sealed_len(SECRET_VALUE_MAX + 7) > SECRET_PIECE * SECRET_PIECES);
    }

    /// A named secret's places and the lock's, through `files` with a
    /// scratch home (never the system's store).
    #[test]
    fn a_named_secret_is_kept_in_its_place_and_meets_no_other_kind() {
        let paths = scratch("named");
        let keys = paths.root().join("keys");
        let read = |name: &str, slot| {
            pieces::read(SECRET_PIECES, |part| files::read_checked(&paths, &Secret::Named(name, slot, part)))
        };
        let write = |name: &str, slot, text: &str| {
            pieces::write(text, SECRET_PIECE, SECRET_PIECES, |part, piece| {
                files::write(&paths, &Secret::Named(name, slot, part), piece)
            })
        };
        assert_eq!(read("token", Slot::A).unwrap(), None);
        let long = crate::secret_lock::plain(&"v".repeat(3000));
        write("token", Slot::A, &long).unwrap();
        write("token", Slot::B, "octet-secret/1;plain;b3RoZXI=").unwrap();
        assert_eq!(read("token", Slot::A).unwrap().as_deref(), Some(long.as_str()));
        assert_eq!(read("token", Slot::B).unwrap().as_deref(), Some("octet-secret/1;plain;b3RoZXI="));
        assert!(keys.join(".secret-token.a").is_file());
        assert!(keys.join(".secret-token.a.3").is_file());
        assert!(keys.join(".secret-token.b").is_file());
        files::write(&paths, &Secret::SecretsLock(Slot::A), "octet-secrets-lock/1;x").unwrap();
        assert!(keys.join(".secrets-lock.a").is_file());
        // No name meets another kind's file, nor the lock's, nor another
        // name's places.
        let named = |name, slot, part| files::file(&paths, &Secret::Named(name, slot, part));
        let others = [
            files::file(&paths, &Secret::UpdateToken),
            files::file(&paths, &Secret::ApiKey("token")),
            files::file(&paths, &Secret::ApiKey(".secret-token.a")),
            files::file(&paths, &Secret::ConnectKey("network")),
            files::file(&paths, &Secret::GithubToken("token")),
            files::file(&paths, &Secret::ServerKey("token", 0)),
            files::file(&paths, &Secret::ServerKey("token", 1)),
            files::file(&paths, &Secret::SecretsLock(Slot::A)),
            files::file(&paths, &Secret::SecretsLock(Slot::B)),
        ];
        for name in ["token", "lock", "s-lock", "secrets-lock", "a", "token-a", "1"] {
            for slot in [Slot::A, Slot::B] {
                for part in [0, 1, 15] {
                    assert!(!others.contains(&named(name, slot, part)), "{name} {slot:?} {part}");
                }
            }
        }
        assert_ne!(named("token", Slot::A, 1), named("token-a", Slot::A, 0));
        assert_ne!(named("token", Slot::A, 0), named("token", Slot::B, 0));
        // The public functions refuse a name that is not one.
        assert!(named_secret(&paths, "../x", Slot::A).is_err());
        assert!(set_named_secret(&paths, "Bad", Slot::A, "x").is_err());
        // Clearing one place leaves the other.
        pieces::clear(
            SECRET_PIECES,
            |part| files::read_checked(&paths, &Secret::Named("token", Slot::A, part)),
            |part| files::clear(&paths, &Secret::Named("token", Slot::A, part)),
        )
        .unwrap();
        assert_eq!(read("token", Slot::A).unwrap(), None);
        assert!(!keys.join(".secret-token.a.3").exists());
        assert!(read("token", Slot::B).unwrap().is_some());
        assert_eq!(Slot::A.other(), Slot::B);
        assert_eq!(Slot::B.other(), Slot::A);
        let _ = std::fs::remove_dir_all(paths.root());
    }
}
