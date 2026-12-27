//! What the person's machines have in common (the shared set): the names
//! of its kinds, the limits, and the one way an item's content is turned
//! into a hash, so that every crate and every machine gets the same text
//! for the same content.

use serde_json::Value;
use sha2::{Digest, Sha256};

/// A Model Profile; the name is its alias.
pub const PROFILE: &str = "profile";
/// One of the shared switches ([`SETTINGS`]).
pub const SETTING: &str = "setting";
/// The person's own working rules; the only name is [`RULES_NAME`].
pub const RULES: &str = "rules";
/// A skill of the person's own: a folder as one package.
pub const SKILL: &str = "skill";
/// An agent of the person's own: one file.
pub const AGENT: &str = "agent";
/// A `/command` of the person's own: one file.
pub const COMMAND: &str = "command";

/// An API-key account; the name is the account's id. Secret: its content
/// (service, label, address and the key itself) only ever travels sealed.
pub const ACCOUNT: &str = "account";
/// A tool server of the person's own list (`mcp.json`); the name is the
/// server's. Secret: its whole entry only ever travels sealed.
pub const TOOL_SERVER: &str = "tool_server";
/// A GitHub account whose token the person pasted; the name is the
/// account's id. Secret: its content (label, host, login and the token
/// itself) only ever travels sealed. An account of the person's own `gh`
/// is never shared (each computer has its own `gh`).
pub const GITHUB_ACCOUNT: &str = "github_account";

/// A subscription account one machine is signed in to, as that machine
/// tells the others: named `<its device id>.<the account's id>`, which only
/// that machine may change (Connect deletes it with the device). Its
/// content is a [`SignedIn`] and nothing else: never a login, a token or a
/// path.
pub const SIGNED_IN: &str = "signed_in";

/// The content of a `signed_in` item: exactly the four things machines tell
/// each other about a subscription (which service, the label the person
/// gave it, who it is signed in as, its id in Octet), and the machine.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct SignedIn {
    pub device: String,
    pub account: String,
    pub provider: String,
    pub label: String,
    /// Empty when the machine does not know who is signed in.
    #[serde(default)]
    pub identity: String,
}

impl SignedIn {
    /// The item's name: `<device>.<account>`.
    pub fn name(&self) -> String {
        format!("{}.{}", self.device, self.account)
    }
}

/// Whether the content of this kind is secret: sealed with the machines'
/// network key wherever it leaves the engine, and hashed with that key.
pub fn is_secret(kind: &str) -> bool {
    kind == ACCOUNT || kind == TOOL_SERVER || kind == GITHUB_ACCOUNT
}

/// The name of the one `rules` item.
pub const RULES_NAME: &str = "rules";

/// The switches and preferences that are shared across Connect devices, by
/// the name of their item. A setting is an item only while its value differs
/// from the built-in default. Machine-specific settings (paths, local trust,
/// autostart, background stay-on, Connect access level, local speech model)
/// stay with their machine.
pub const SETTINGS: [&str; 43] = [
    "failover",
    "failover_return_to_primary",
    "notifications",
    "alert_prefs",
    "keep_awake",
    "keep_awake_on_ac_only",
    "sub_agents",
    "house_rules",
    "agent_models",
    "router_tiers",
    "disabled_skills",
    "disabled_mcp_servers",
    "voice_words",
    "voice_language",
    "voice_languages",
    "voice_cleanup",
    "guard",
    "wait_for_reset",
    "longest_wait",
    "written_names",
    "claude_keeps_memory",
    "codex_shared",
    "provider_updates",
    "auto_update_providers",
    "auto_update",
    "removed_builtins",
    "auto_compact_percent",
    "auto_compact_by_provider",
    "finish_sound",
    "enter_steers",
    "shortcuts",
    "diff_layout",
    "list_arrange",
    "show_archived",
    "search_archived",
    "fast_steer",
    "github_owner_rules",
    "side_question_target",
    "favorite_models",
    "resize_images",
    "tool_search_api",
    "claude_tool_search",
    "mcp_tool_gateway",
];

/// The most a skill's files may hold together, and a file of text (the
/// rules, an agent, a command) alone.
pub const BYTES_MAX: u64 = 1024 * 1024;
/// The most files a skill may have.
pub const SKILL_FILES_MAX: usize = 200;
/// The longest name of an item, of a file, or of one folder on the way.
pub const NAME_MAX: usize = 100;
/// The longest path of a file inside a skill.
pub const PATH_MAX: usize = 400;

/// The hash of an item's content: SHA-256, as 64 small hexadecimal
/// characters, over one fixed writing of the content ([`written`]). Equal
/// on every machine and system exactly when the content is equal.
pub fn hash(content: &Value) -> String {
    let digest = Sha256::digest(written(content));
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The one writing of a content that is hashed: JSON without any blanks,
/// the keys of every object in the order of their bytes, lists in their
/// own order, text escaped the way `serde_json` escapes it. Nothing inside
/// a text is touched: a file's line endings are part of its content.
pub fn written(content: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    write(content, &mut out);
    out
}

fn write(value: &Value, out: &mut Vec<u8>) {
    match value {
        Value::Array(items) => {
            out.push(b'[');
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    out.push(b',');
                }
                write(item, out);
            }
            out.push(b']');
        }
        Value::Object(fields) => {
            let mut keys: Vec<&String> = fields.keys().collect();
            keys.sort();
            out.push(b'{');
            for (at, key) in keys.into_iter().enumerate() {
                if at > 0 {
                    out.push(b',');
                }
                write(&Value::String(key.clone()), out);
                out.push(b':');
                write(&fields[key], out);
            }
            out.push(b'}');
        }
        // Nothing, yes and no, a number, a text: one writing each.
        plain => out.extend_from_slice(plain.to_string().as_bytes()),
    }
}

/// The key the person's machines seal shared secrets with: 32 random
/// bytes and a short random id that says which key it is. Octet Connect's
/// hub never has it. This is only its form: making one, sealing it to a
/// machine and keeping it are done elsewhere (the link, the key store).
#[derive(Clone, PartialEq, Eq)]
pub struct NetworkKey {
    /// Small letters and digits; tells one key from the next.
    pub id: String,
    pub bytes: [u8; 32],
}

impl NetworkKey {
    /// The text the key store keeps: the id, a dot, and the bytes as 64
    /// small hexadecimal characters.
    pub fn to_text(&self) -> String {
        let hex: String = self.bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        format!("{}.{hex}", self.id)
    }

    /// Read that text. `None`: it is not one.
    pub fn from_text(text: &str) -> Option<Self> {
        let (id, hex) = text.trim().split_once('.')?;
        if !Self::plain_id(id) || hex.len() != 64 || !hex.is_ascii() {
            return None;
        }
        let mut bytes = [0u8; 32];
        for (at, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&hex[at * 2..at * 2 + 2], 16).ok()?;
        }
        Some(Self { id: id.to_string(), bytes })
    }

    /// Whether `id` can be a key's id: 1 to 32 small letters and digits.
    pub fn plain_id(id: &str) -> bool {
        (1..=32).contains(&id.len()) && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    }
}

impl std::fmt::Debug for NetworkKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The bytes are never printed.
        write!(f, "NetworkKey({})", self.id)
    }
}

/// Whether `name` can name an item that is a file or a folder on every
/// system: one plain name, nothing [`crate::paths::safe_file_name`] would
/// change, so no `/`, `\` or `..`, no name a system keeps for itself and
/// none that starts with a dot.
pub fn plain_name(name: &str) -> bool {
    plain_part(name) && crate::paths::safe_file_name(name) == name
}

/// Whether `path` can be the path of a file inside a skill: plain parts
/// ([`plain_part`]) joined by `/`, so it never leaves the skill's folder.
pub fn plain_path(path: &str) -> bool {
    !path.is_empty() && path.chars().count() <= PATH_MAX && path.split('/').all(plain_part)
}

/// Whether `part` can be the name of one file or folder inside a skill on
/// every system. Looser than [`plain_name`]: a name may start with a dot.
pub fn plain_part(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or_default().to_ascii_uppercase();
    let numbered = |prefix: &str| {
        stem.strip_prefix(prefix)
            .is_some_and(|rest| rest.len() == 1 && rest != "0" && rest.as_bytes()[0].is_ascii_digit())
    };
    !part.is_empty()
        && part != "."
        && part != ".."
        && part.chars().count() <= NAME_MAX
        && !part.chars().any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c))
        && !part.starts_with(' ')
        && !part.ends_with([' ', '.'])
        && !["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        && !numbered("COM")
        && !numbered("LPT")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_same_content_has_the_same_hash_whatever_the_order_of_its_keys() {
        let one: Value =
            serde_json::from_str(r#"{"alias":"coder","rows":[{"provider":"claude","model":"opus"}],"n":1}"#)
                .unwrap();
        let other: Value = serde_json::from_str(
            "{ \"n\": 1,\n \"rows\": [ { \"model\": \"opus\", \"provider\": \"claude\" } ],\r\n \"alias\": \"coder\" }",
        )
        .unwrap();
        assert_eq!(hash(&one), hash(&other));
        assert_eq!(
            String::from_utf8(written(&other)).unwrap(),
            r#"{"alias":"coder","n":1,"rows":[{"model":"opus","provider":"claude"}]}"#
        );
        // A list is in its own order: another order is another content.
        assert_ne!(hash(&json!(["a", "b"])), hash(&json!(["b", "a"])));
        assert_ne!(hash(&json!({ "a": 1 })), hash(&json!({ "a": 2 })));
        assert_ne!(hash(&json!(true)), hash(&json!("true")));
    }

    #[test]
    fn the_hash_is_one_fixed_text_on_every_system() {
        // Worked out once by hand (`printf '%s' '"hello"' | sha256sum`):
        // a build on another system that got another text would fail here.
        assert_eq!(hash(&json!("hello")), "5aa762ae383fbb727af3c7a36d4940a5b8c40a989452d2304fc958ff3f354e7a");
        assert_eq!(
            hash(&json!({ "b": [1, null, false], "a": "é\n" })),
            hash(&serde_json::from_str::<Value>("{\"a\":\"\\u00e9\\n\",\"b\":[1,null,false]}").unwrap()),
            "however a text was escaped on its way in"
        );
        assert_eq!(hash(&json!("x")).len(), 64);
    }

    #[test]
    fn line_endings_inside_a_text_are_content_and_are_never_changed() {
        let unix = json!("one\ntwo\n");
        let windows = json!("one\r\ntwo\r\n");
        assert_ne!(hash(&unix), hash(&windows), "other bytes, another hash");
        assert_eq!(written(&windows), br#""one\r\ntwo\r\n""#.to_vec(), "written as it is, on every system");
        // A file's bytes travel as base64, which has no line endings at all.
        assert_ne!(hash(&json!({ "files": { "a": "YQo=" } })), hash(&json!({ "files": { "a": "YQ0K" } })));
    }

    #[test]
    fn a_network_key_is_written_and_read_back_and_never_printed() {
        let key = NetworkKey { id: "k7x2".into(), bytes: [0xab; 32] };
        let text = key.to_text();
        assert_eq!(text, format!("k7x2.{}", "ab".repeat(32)));
        assert_eq!(
            NetworkKey::from_text(&format!(
                " {text}
"
            )),
            Some(key.clone())
        );
        assert!(!format!("{key:?}").contains("abab"));
        for wrong in ["", "k7x2", "k7x2.", ".abab", "K7.abab", &format!("k.{}", "zz".repeat(32)), &text[..40]]
        {
            assert_eq!(NetworkKey::from_text(wrong), None, "{wrong}");
        }
        assert!(is_secret(ACCOUNT) && is_secret(TOOL_SERVER) && !is_secret(SKILL) && !is_secret(PROFILE));
        assert!(is_secret(GITHUB_ACCOUNT));
    }

    #[test]
    fn a_name_is_one_plain_file_name() {
        for good in ["review", "my-skill", "code_review", "v1.2", "Grüße", "my skill"] {
            assert!(plain_name(good), "{good}");
        }
        let long = "x".repeat(101);
        for bad in [
            "",
            ".",
            "..",
            "a/b",
            "a\\b",
            "../x",
            "/abs",
            "C:\\x",
            "c:x",
            ".hidden",
            "trailing.",
            "trailing ",
            " leading",
            "con",
            "COM1",
            "nul.md",
            "a\nb",
            "what?",
            long.as_str(),
        ] {
            assert!(!plain_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_path_inside_a_skill_stays_inside_it() {
        for good in ["SKILL.md", "scripts/run.sh", "a/b/c.bin", ".gitignore", "notes/.keep"] {
            assert!(plain_path(good), "{good}");
        }
        let deep = vec!["folder"; 80].join("/");
        for bad in [
            "",
            "../x",
            "a/../../x",
            "/etc/passwd",
            "C:/x",
            "C:\\x",
            "a\\b",
            "a//b",
            "a/",
            "./a",
            "a/./b",
            "a/con/b",
            "a/b.",
            deep.as_str(),
        ] {
            assert!(!plain_path(bad), "{bad:?}");
        }
    }
}
