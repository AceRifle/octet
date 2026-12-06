//! Files attached to a message, and the user's own tool servers.
//!
//! Both look at files (the attached ones; the lists of tool servers), so
//! the looking is done off the engine's loop.

use std::path::PathBuf;

use octet_backend::McpSource;
use octet_core::model::{Attachment, AttachmentKind, MAX_ATTACHMENTS, MAX_IMAGE_BYTES};
use octet_routing::mcp;

use super::*;

/// The files a message names as attached.
pub(super) fn attached(request: &Request) -> &[PathBuf] {
    match request {
        Request::Send { attachments, .. } => attachments,
        // A queued message that is pushed in brings the files it was queued with.
        Request::Steer { attachments, queue_id: None, .. } => attachments,
        _ => &[],
    }
}

/// Whether these files can go with a message: each a file that exists and
/// can be read, not too many, no picture too large. `Err` is the sentence
/// the user is told; nothing is sent then. Looks at the disk.
pub(super) fn check_attachments(paths: &[PathBuf]) -> Result<()> {
    if paths.len() > MAX_ATTACHMENTS {
        bail!("A message can have at most {MAX_ATTACHMENTS} files attached.");
    }
    for path in paths {
        let shown = path.display();
        if !path.is_absolute() {
            bail!("Octet needs the whole path of an attached file, and {shown} is not one.");
        }
        let Ok(meta) = std::fs::metadata(path) else {
            bail!("There is no file at {shown}, so the message was not sent.");
        };
        if !meta.is_file() {
            bail!("{shown} is a folder, not a file. Only files can be attached.");
        }
        if std::fs::File::open(path).is_err() {
            bail!("Octet cannot read {shown}, so the message was not sent.");
        }
        if AttachmentKind::of(path) == AttachmentKind::Image && meta.len() > MAX_IMAGE_BYTES {
            bail!(
                "The picture {} is larger than 10 MB, which is the most a picture can be.",
                Attachment::of(path).name
            );
        }
    }
    Ok(())
}

/// An error as a sentence: a capital first, a full stop last.
fn sentence(err: &anyhow::Error) -> String {
    let text = format!("{err:#}");
    let mut letters = text.chars();
    let mut out: String = match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => return "It did not work.".into(),
    };
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

impl Engine {
    /// The user's tool servers and, with a project folder, that project's.
    /// Read from their files off the loop; no secret is part of the answer.
    pub(super) fn mcp_servers(
        &mut self,
        reply: Reply,
        project_dir: Option<PathBuf>,
    ) -> Result<Option<Response>> {
        let paths = self.paths.clone();
        let disabled = self.settings.disabled_mcp_servers.clone();
        let trusted = self.settings.trusted_mcp_projects.clone();
        self.later(
            reply,
            move || {
                let project = project_dir.as_deref();
                let trusted = project.is_some_and(|dir| mcp::is_trusted(&trusted, dir));
                Ok(mcp::list(&paths, project, &disabled, trusted))
            },
            |_, listed| listed.map(Response::McpServers),
        );
        Ok(None)
    }

    /// Try a tool server out: start it, ask for its tools, stop it. Off the
    /// loop; the answer is one sentence either way, and never holds a value
    /// of the server's environment or headers.
    pub(super) fn mcp_test(
        &mut self,
        reply: Reply,
        name: String,
        project_dir: Option<PathBuf>,
    ) -> Result<Option<Response>> {
        let paths = self.paths.clone();
        let trusted = self.settings.trusted_mcp_projects.clone();
        self.later(
            reply,
            move || {
                let project = project_dir.as_deref();
                let Some(server) = mcp::load(&paths, project)
                    .into_iter()
                    .find(|server| server.name.eq_ignore_ascii_case(&name))
                else {
                    bail!("There is no tool server called `{name}`.");
                };
                // A project's server is a program the project chose: it is
                // not started, not even to try it, before the user said so.
                if server.source == McpSource::Project
                    && !project.is_some_and(|dir| mcp::is_trusted(&trusted, dir))
                {
                    bail!(
                        "{} comes from this project's .mcp.json, which you have not allowed yet. Allow the \
                         project's tool servers first (in a terminal: octet mcp trust).",
                        server.name
                    );
                }
                let tried = tokio::runtime::Handle::current().block_on(octet_backend::mcp::test(&server));
                tried.map_err(|err| anyhow!(sentence(&err)))
            },
            |_, told| told.map(|text| Response::Done { text }),
        );
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("octet-attach-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn files_that_cannot_go_with_a_message_are_refused_in_a_sentence() {
        let dir = scratch("check");
        let notes = dir.join("notes.txt");
        std::fs::write(&notes, "hello").unwrap();
        let shot = dir.join("shot.png");
        std::fs::write(&shot, [0u8; 16]).unwrap();
        assert!(check_attachments(&[notes.clone(), shot.clone()]).is_ok());
        assert!(check_attachments(&[]).is_ok());

        let told = |paths: &[PathBuf]| check_attachments(paths).unwrap_err().to_string();
        assert!(told(&[dir.join("gone.txt")]).starts_with("There is no file at "));
        assert!(told(std::slice::from_ref(&dir)).contains("is a folder, not a file"));
        assert!(told(&[PathBuf::from("notes.txt")]).contains("whole path"));
        assert_eq!(told(&vec![notes.clone(); 21]), "A message can have at most 20 files attached.");
        assert!(check_attachments(&vec![notes.clone(); 20]).is_ok());

        // A picture has a size limit; another file has none.
        let big = dir.join("big.JPG");
        let file = std::fs::File::create(&big).unwrap();
        file.set_len(MAX_IMAGE_BYTES + 1).unwrap();
        assert_eq!(
            told(std::slice::from_ref(&big)),
            "The picture big.JPG is larger than 10 MB, which is the most a picture can be."
        );
        let exact = dir.join("exact.png");
        std::fs::File::create(&exact).unwrap().set_len(MAX_IMAGE_BYTES).unwrap();
        let large = dir.join("large.bin");
        std::fs::File::create(&large).unwrap().set_len(MAX_IMAGE_BYTES + 1).unwrap();
        assert!(check_attachments(&[exact, large]).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_error_is_told_as_a_sentence() {
        let err = anyhow!("program not found").context("could not start the notes tool server");
        assert_eq!(sentence(&err), "Could not start the notes tool server: program not found.");
        assert_eq!(sentence(&anyhow!("It is done.")), "It is done.");
    }
}
