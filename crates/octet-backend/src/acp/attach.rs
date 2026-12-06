//! Attached files that are not pictures, for a program that takes them in a
//! message (`promptCapabilities.embeddedContext`): a text file as its text
//! (an embedded `resource`), a PDF as a link to it (`resource_link`), as T3
//! Code gives them to Antigravity (`AntigravityAcpSupport.ts`,
//! `buildAntigravityPrompt`). The message's text still lists every file, so
//! one that is left out here can still be opened from its path.

use std::path::{Path, PathBuf};

use octet_core::model::{extension_of, Attachment};
use serde_json::{json, Value};

/// The largest text file given as its text (1 MiB, as T3 Code).
const TEXT_MAX: u64 = 1024 * 1024;
/// The most all the files of one message may add up to (50 MiB, as T3 Code).
const TOTAL_MAX: u64 = 50 * 1024 * 1024;

/// The endings of a text file (T3 Code's list), and the kind of text each
/// is; one that has no kind of its own is plain text.
const TEXT_ENDINGS: [(&str, &str); 47] = [
    ("txt", "text/plain"),
    ("md", "text/markdown"),
    ("mdx", "text/markdown"),
    ("json", "application/json"),
    ("jsonl", "application/jsonl"),
    ("yaml", "application/yaml"),
    ("yml", "application/yaml"),
    ("toml", "application/toml"),
    ("xml", "application/xml"),
    ("csv", "text/csv"),
    ("tsv", "text/tab-separated-values"),
    ("js", "text/javascript"),
    ("jsx", "text/javascript"),
    ("mjs", "text/javascript"),
    ("cjs", "text/javascript"),
    ("ts", "application/typescript"),
    ("tsx", "application/typescript"),
    ("html", "text/html"),
    ("css", "text/css"),
    ("scss", "text/x-scss"),
    ("less", "text/x-less"),
    ("py", "text/x-python"),
    ("rs", "text/x-rust"),
    ("go", "text/x-go"),
    ("java", "text/x-java"),
    ("kt", "text/x-kotlin"),
    ("swift", "text/x-swift"),
    ("c", "text/x-c"),
    ("h", "text/x-c"),
    ("cc", "text/x-c++"),
    ("cpp", "text/x-c++"),
    ("hpp", "text/x-c++"),
    ("cs", "text/x-csharp"),
    ("rb", "text/x-ruby"),
    ("php", "text/x-php"),
    ("sh", "application/x-sh"),
    ("bash", "application/x-sh"),
    ("zsh", "application/x-sh"),
    ("sql", "text/x-sql"),
    ("graphql", "text/plain"),
    ("svelte", "text/plain"),
    ("vue", "text/plain"),
    ("log", "text/plain"),
    ("diff", "text/x-diff"),
    ("patch", "text/x-diff"),
    ("ini", "text/plain"),
    ("conf", "text/plain"),
];

/// What a file is given as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sort {
    /// Its text, of this kind.
    Text(&'static str),
    /// A link to it.
    Pdf,
}

fn sort_of(path: &Path) -> Option<Sort> {
    let ending = extension_of(path)?;
    if ending == "pdf" {
        return Some(Sort::Pdf);
    }
    TEXT_ENDINGS.iter().find(|(known, _)| *known == ending).map(|(_, kind)| Sort::Text(kind))
}

/// The file's address (`file:///C:/work/notes.txt`).
fn file_uri(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let text = text.strip_prefix("//?/").unwrap_or(&text).to_string();
    let mut uri = String::from("file://");
    if !text.starts_with('/') {
        uri.push('/');
    }
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' | b':' => {
                uri.push(byte as char)
            }
            other => uri.push_str(&format!("%{other:02X}")),
        }
    }
    uri
}

/// The text of a file, when it is one: UTF-8 (or UTF-16 with its mark) and
/// no NUL in it. Anything else stays a path for the program's own tools.
fn text_of(bytes: &[u8]) -> Option<String> {
    let text = match bytes {
        [0xff, 0xfe, rest @ ..] | [0xfe, 0xff, rest @ ..] if rest.len() % 2 == 0 => {
            let little = bytes[0] == 0xff;
            let units: Vec<u16> = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| if little { u16::from_le_bytes(*pair) } else { u16::from_be_bytes(*pair) })
                .collect();
            String::from_utf16(&units).ok()?
        }
        _ => String::from_utf8(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes).to_vec()).ok()?,
    };
    (!text.contains('\0')).then_some(text)
}

/// The blocks for the files of one message that are neither pictures nor
/// too large, read from disk; a file that cannot be read, or is no text, is
/// left out (it is listed in the message all the same).
pub(crate) async fn embedded(attachments: &[Attachment]) -> Vec<Value> {
    let files: Vec<(PathBuf, String)> = attachments
        .iter()
        .filter(|attachment| !attachment.is_image())
        .map(|attachment| (attachment.path.clone(), attachment.name.clone()))
        .collect();
    if files.is_empty() {
        return Vec::new();
    }
    tokio::task::spawn_blocking(move || blocks(&files)).await.unwrap_or_default()
}

fn blocks(files: &[(PathBuf, String)]) -> Vec<Value> {
    let mut total = 0u64;
    let mut out = Vec::new();
    for (path, name) in files {
        let Some(sort) = sort_of(path) else { continue };
        let Ok(meta) = std::fs::metadata(path) else { continue };
        if !meta.is_file() {
            continue;
        }
        let size = meta.len();
        let limit = match sort {
            Sort::Text(_) => TEXT_MAX,
            Sort::Pdf => TOTAL_MAX,
        };
        if size > limit || total + size > TOTAL_MAX {
            continue;
        }
        let uri = file_uri(path);
        match sort {
            Sort::Pdf => {
                total += size;
                out.push(json!({ "type": "resource_link", "uri": uri, "name": name,
                                 "mimeType": "application/pdf", "size": size }));
            }
            Sort::Text(kind) => {
                let Ok(bytes) = std::fs::read(path) else { continue };
                if bytes.len() as u64 > TEXT_MAX || total + bytes.len() as u64 > TOTAL_MAX {
                    continue;
                }
                let Some(text) = text_of(&bytes) else { continue };
                total += bytes.len() as u64;
                out.push(json!({ "type": "resource",
                                 "resource": { "uri": uri, "mimeType": kind, "text": text } }));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use octet_core::model::AttachmentKind;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("octet-acp-attach-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn attached(path: &Path) -> Attachment {
        Attachment {
            path: path.to_path_buf(),
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            kind: AttachmentKind::of(path),
        }
    }

    #[tokio::test]
    async fn text_files_go_as_their_text_and_a_pdf_as_a_link() {
        let folder = folder("kinds");
        let notes = folder.join("notes.md");
        std::fs::write(&notes, "# Plan\nship it\n").unwrap();
        let pdf = folder.join("paper.pdf");
        std::fs::write(&pdf, b"%PDF-1.4 fake").unwrap();
        let picture = folder.join("shot.png");
        std::fs::write(&picture, b"\x89PNG").unwrap();
        let binary = folder.join("data.json");
        std::fs::write(&binary, b"{\0}").unwrap();
        let unknown = folder.join("tool.exe");
        std::fs::write(&unknown, b"MZ").unwrap();
        let wide = folder.join("wide.txt");
        let mut utf16 = vec![0xff, 0xfe];
        utf16.extend("hé".encode_utf16().flat_map(u16::to_le_bytes));
        std::fs::write(&wide, utf16).unwrap();
        let gone = folder.join("gone.txt");

        let list: Vec<Attachment> = [&notes, &pdf, &picture, &binary, &unknown, &wide, &gone]
            .into_iter()
            .map(|path| attached(path))
            .collect();
        let blocks = embedded(&list).await;
        assert_eq!(blocks.len(), 3, "{blocks:?}");
        assert_eq!(blocks[0]["type"], "resource");
        assert_eq!(blocks[0]["resource"]["mimeType"], "text/markdown");
        assert_eq!(blocks[0]["resource"]["text"], "# Plan\nship it\n");
        let uri = blocks[0]["resource"]["uri"].as_str().unwrap();
        assert!(uri.starts_with("file:///") && uri.ends_with("/notes.md"), "{uri}");
        assert_eq!(blocks[1]["type"], "resource_link");
        assert_eq!(blocks[1]["name"], "paper.pdf");
        assert_eq!(blocks[1]["mimeType"], "application/pdf");
        assert_eq!(blocks[1]["size"], 13);
        assert_eq!(blocks[2]["resource"]["text"], "hé");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[tokio::test]
    async fn a_text_file_over_a_megabyte_stays_a_path() {
        let folder = folder("big");
        let big = folder.join("big.txt");
        std::fs::write(&big, "x".repeat(TEXT_MAX as usize + 1)).unwrap();
        let small = folder.join("small.txt");
        std::fs::write(&small, "fits").unwrap();
        let blocks = embedded(&[attached(&big), attached(&small)]).await;
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0]["resource"]["text"], "fits");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_path_becomes_a_file_address() {
        assert_eq!(file_uri(Path::new("/home/me/a b.txt")), "file:///home/me/a%20b.txt");
        assert_eq!(file_uri(Path::new("C:\\work\\notes.txt")), "file:///C:/work/notes.txt");
        assert_eq!(file_uri(Path::new("\\\\?\\C:\\work\\é.txt")), "file:///C:/work/%C3%A9.txt");
    }
}
