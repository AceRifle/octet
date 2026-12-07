//! Copying a project from another computer in pieces (`Request::ProjectTake`)
//! and unpacking it into a folder on this computer, and packing a folder on
//! this computer for sending (`Request::ProjectPack`, `Request::ProjectPackDrop`).

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use base64::Engine as _;
use common::*;
use octet_core::attachments::is_plain;
use octet_core::proto::{Notification, ProjectSent, ATTACHMENT_PUT_PIECE, PROJECT_SEND_MOST};
use octet_workspace::{pack, Packing};

/// Piece size in raw bytes (base64 expands 190 000 bytes to ~253 336 chars,
/// under `ATTACHMENT_PUT_PIECE`).
const PIECE_BYTES: usize = 190_000;

/// Copies that go quiet are deleted after this long (every test in this file
/// passes it, because `common::setup` runs once and the first harness's
/// variables count for all).
const QUIET: (&str, &str) = ("OCTET_UPLOAD_QUIET_SECS", "4");
/// Finished packs nobody drops are deleted after this long.
const PACK_KEEP: (&str, &str) = ("OCTET_PACK_KEEP_SECS", "6");

async fn start(name: &str) -> Harness {
    let global = Path::new(env!("CARGO_TARGET_TMPDIR")).join("project-send-gitconfig-none");
    Harness::start_with(
        name,
        &[("GIT_CONFIG_NOSYSTEM", "1"), ("GIT_CONFIG_GLOBAL", global.to_str().unwrap()), QUIET, PACK_KEEP],
    )
    .await
}

/// The home folder the tests' Octet takes for the person's.
fn user_home() -> PathBuf {
    PathBuf::from(std::env::var_os("OCTET_USER_HOME").expect("set by the tests' setup"))
}

fn encode(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// What git/unpack said while it ran, and how it ended.
async fn clone_end(h: &mut Harness, id: &str) -> (Vec<String>, Option<PathBuf>, Option<String>) {
    let mut said = Vec::new();
    loop {
        let notice = h
            .notice(|notice| {
                matches!(notice, Notification::ProjectCloneSaid { id: of, .. }
                    | Notification::ProjectCloneDone { id: of, .. } if of == id)
            })
            .await;
        match notice {
            Notification::ProjectCloneSaid { text, .. } => said.push(text),
            Notification::ProjectCloneDone { path, error, .. } => return (said, path, error),
            _ => unreachable!(),
        }
    }
}

/// What packing said while it ran, and how it ended.
async fn pack_end(h: &mut Harness, id: &str) -> (Vec<String>, Option<ProjectSent>, Option<String>) {
    let mut said = Vec::new();
    loop {
        let notice = h
            .notice(|notice| {
                matches!(notice, Notification::ProjectPackSaid { id: of, .. }
                    | Notification::ProjectPackDone { id: of, .. } if of == id)
            })
            .await;
        match notice {
            Notification::ProjectPackSaid { text, .. } => said.push(text),
            Notification::ProjectPackDone { about, error, .. } => return (said, about, error),
            _ => unreachable!(),
        }
    }
}

/// Every name in a folder (none when it is not there).
fn names(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut names: Vec<String> =
        entries.flatten().map(|entry| entry.file_name().to_string_lossy().into()).collect();
    names.sort();
    names
}

fn no_half_made_clone(dir: &Path) {
    let left: Vec<String> = names(dir).into_iter().filter(|name| name.contains(".octet-clone-")).collect();
    assert!(left.is_empty(), "left behind in {}: {left:?}", dir.display());
}

/// Send `file` in pieces of `PIECE_BYTES` bytes through `Client::project_take`
/// and return the destination path.
async fn send_pack(
    client: &octet_engine::Client,
    id: &str,
    file: &Path,
    about: &ProjectSent,
    into: Option<&Path>,
) -> anyhow::Result<PathBuf> {
    let bytes = std::fs::read(file)?;
    let pieces: Vec<&[u8]> = bytes.chunks(PIECE_BYTES).collect();
    let count = pieces.len().max(1);
    let mut dest = PathBuf::new();
    for index in 0..count {
        let chunk = pieces.get(index).copied().unwrap_or_default();
        let last = index + 1 == count;
        let meta = (index == 0).then_some(about);
        let target = (index == 0).then_some(into).flatten();
        dest = client.project_take(id, index as u32, last, encode(chunk), meta, target).await?;
    }
    Ok(dest)
}

/// Deterministic incompressible bytes (xorshift64 over a fixed seed).
fn incompressible(len: usize) -> Vec<u8> {
    let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let remaining = len - out.len();
        out.extend_from_slice(&state.to_le_bytes()[..remaining.min(8)]);
    }
    out
}

/// Build a scratch git repository with a commit, a changed file, a new file,
/// a 600 KB incompressible binary file (so the pack spans >= 3 pieces),
/// an ignored file, an excluded file and an origin address.
fn make_sample_repo(h: &Harness, folder_name: &str) -> (PathBuf, Vec<u8>) {
    let src = h.scratch().join("src").join(folder_name);
    std::fs::create_dir_all(&src).unwrap();
    make_repo(&src);
    std::fs::write(src.join(".gitignore"), "ignored.log\n").unwrap();
    std::fs::write(src.join("tracked.txt"), "one\n").unwrap();
    git(&src, &["add", "-A"]);
    git(&src, &["commit", "--quiet", "-m", "initial"]);
    git(&src, &["remote", "add", "origin", "https://github.com/me/sample.git"]);

    // Working-tree changes and local files.
    let blob = incompressible(600_000);
    std::fs::write(src.join("tracked.txt"), "changed\n").unwrap();
    std::fs::write(src.join("new.txt"), "brand new\n").unwrap();
    std::fs::write(src.join("blob.bin"), &blob).unwrap();
    std::fs::write(src.join("ignored.log"), "do not send\n").unwrap();
    std::fs::write(src.join("LOCAL.md"), "local notes\n").unwrap();
    let exclude = src.join(".git").join("info").join("exclude");
    std::fs::create_dir_all(exclude.parent().unwrap()).unwrap();
    std::fs::write(exclude, "LOCAL.md\n").unwrap();
    (src, blob)
}

/// Build a sample repository and pack it directly in the test process.
fn make_packed_repo(h: &Harness, folder_name: &str) -> (PathBuf, ProjectSent, Vec<u8>) {
    let (src, blob) = make_sample_repo(h, folder_name);
    let work = h.scratch().join(format!("work-{folder_name}"));
    let out = h.scratch().join(format!("{folder_name}.bundle"));
    let stop = AtomicBool::new(false);
    let about =
        pack(&Packing { folder: &src, work: &work, out: &out, most: PROJECT_SEND_MOST }, &stop, |_| {})
            .unwrap();
    (out, about, blob)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_sent_in_pieces_arrives_as_it_was() {
    let mut h = start("send-full").await;
    let folder_name = format!("sent-proj-{}", octet_core::new_id());
    let (bundle, about, blob) = make_packed_repo(&h, &folder_name);
    let pack_len = std::fs::metadata(&bundle).unwrap().len();
    assert!(pack_len > (2 * PIECE_BYTES) as u64, "pack must span at least 3 pieces, got {pack_len} bytes");

    let id = "copy-full-1";
    let dest = send_pack(&h.client, id, &bundle, &about, None).await.unwrap();
    let projects = user_home().join("projects");
    assert_eq!(dest, projects.join(&folder_name));

    let (said, done, error) = clone_end(&mut h, id).await;
    assert_eq!((done.as_deref(), error.as_deref()), (Some(dest.as_path()), None));
    assert!(said.iter().any(|line| line == "Unpacking…"), "{said:?}");

    let status = git(&dest, &["status", "--porcelain"]);
    assert!(status.contains("M tracked.txt"), "{status:?}");
    assert!(status.contains("?? new.txt"), "{status:?}");
    assert!(status.contains("?? blob.bin"), "{status:?}");
    assert_eq!(std::fs::read(dest.join("blob.bin")).unwrap(), blob, "binary file must arrive byte for byte");
    assert!(!dest.join("ignored.log").exists());
    assert_eq!(std::fs::read_to_string(dest.join("LOCAL.md")).unwrap(), "local notes\n");
    assert_eq!(git(&dest, &["remote", "get-url", "origin"]), "https://github.com/me/sample.git");

    no_half_made_clone(&projects);
    assert!(names(&h.paths.project_send_in_dir()).is_empty());
    assert!(names(&h.paths.root().join("clone")).is_empty());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_piece_sent_again_changes_nothing() {
    let mut h = start("send-repeat").await;
    let folder_name = format!("sent-repeat-{}", octet_core::new_id());
    let (bundle, about, _) = make_packed_repo(&h, &folder_name);
    let bytes = std::fs::read(&bundle).unwrap();
    let pieces: Vec<&[u8]> = bytes.chunks(PIECE_BYTES).collect();
    let count = pieces.len().max(1);
    assert!(count >= 3, "expected at least 3 pieces, got {count}");
    let into = h.scratch().join("dest-repeat");

    let id = "copy-repeat-1";
    for index in 0..count {
        let chunk = pieces.get(index).copied().unwrap_or_default();
        let last = index + 1 == count;
        let meta = (index == 0).then_some(&about);
        let target = (index == 0).then_some(into.as_path());
        let p1 = h.client.project_take(id, index as u32, last, encode(chunk), meta, target).await.unwrap();
        let p2 = h.client.project_take(id, index as u32, last, encode(chunk), meta, target).await.unwrap();
        assert_eq!(p1, into);
        assert_eq!(p2, into);
    }

    let (_, done, error) = clone_end(&mut h, id).await;
    assert_eq!((done.as_deref(), error.as_deref()), (Some(into.as_path()), None));
    assert!(into.join("tracked.txt").is_file());

    // No further clone/unpack notices should arrive for this id.
    let extra = tokio::time::timeout(
        Duration::from_millis(500),
        h.notice(|n| {
            matches!(n, Notification::ProjectCloneDone { id: of, .. }
                | Notification::ProjectCloneSaid { id: of, .. } if of == id)
        }),
    )
    .await;
    assert!(extra.is_err(), "unexpected second clone notice: {extra:?}");
    assert!(into.join("tracked.txt").is_file());

    // Sending the last piece again after the end answers the same path and starts nothing.
    let last_index = count - 1;
    let last_chunk = pieces[last_index];
    let again =
        h.client.project_take(id, last_index as u32, true, encode(last_chunk), None, None).await.unwrap();
    assert_eq!(again, into);
    let extra_after = tokio::time::timeout(
        Duration::from_millis(500),
        h.notice(|n| {
            matches!(n, Notification::ProjectCloneDone { id: of, .. }
                | Notification::ProjectCloneSaid { id: of, .. } if of == id)
        }),
    )
    .await;
    assert!(extra_after.is_err(), "repeating last piece after end started another unpack: {extra_after:?}");
    assert!(into.join("tracked.txt").is_file());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_taken_is_refused_and_leaves_nothing() {
    let h = start("send-refuse").await;
    let about = ProjectSent { name: "app".into(), git: true, size: 10, ..Default::default() };
    let dest = h.scratch().join("should-not-exist");

    // Bad id.
    let err = h
        .client
        .project_take("../x", 0, true, encode(b"0123456789"), Some(&about), Some(&dest))
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(err, "A copy needs a name of 1 to 64 letters, digits, - and _.");
    assert!(names(&h.paths.project_send_in_dir()).is_empty() && !dest.exists());

    // No `about`.
    let err = h
        .client
        .project_take("no-about", 0, true, encode(b"0123456789"), None, Some(&dest))
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(err, "The copy did not say what it is, so nothing was taken.");
    assert!(names(&h.paths.project_send_in_dir()).is_empty() && !dest.exists());

    // Relative `into`.
    let err = h
        .client
        .project_take("rel-into", 0, true, encode(b"0123456789"), Some(&about), Some(Path::new("rel/app")))
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(err, "rel/app is not the whole path of a folder.");
    assert!(names(&h.paths.project_send_in_dir()).is_empty() && !dest.exists());

    // Too large by `about.size`.
    let huge =
        ProjectSent { name: "giant".into(), git: true, size: PROJECT_SEND_MOST + 1, ..Default::default() };
    let err = h
        .client
        .project_take("too-big", 0, false, encode(b"a"), Some(&huge), Some(&dest))
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(err, "giant is larger than 2 GB, which is the most that can be copied to this computer.");
    assert!(names(&h.paths.project_send_in_dir()).is_empty() && !dest.exists());

    // Oversized piece.
    let err = h
        .client
        .project_take("big-piece", 0, false, "A".repeat(ATTACHMENT_PUT_PIECE + 4), Some(&about), Some(&dest))
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(err, "A piece of app was larger than 256 KB, so nothing was copied.");
    assert!(names(&h.paths.project_send_in_dir()).is_empty() && !dest.exists());

    // Skipped piece.
    h.client.project_take("skip", 0, false, encode(b"12345"), Some(&about), Some(&dest)).await.unwrap();
    let err =
        h.client.project_take("skip", 2, true, encode(b"67890"), None, None).await.unwrap_err().to_string();
    assert_eq!(err, "A piece of app did not arrive, so nothing was copied. Send it again from the start.");
    assert!(names(&h.paths.project_send_in_dir()).is_empty() && !dest.exists());

    // Bad base64.
    let err = h
        .client
        .project_take("bad-b64", 0, true, "not base64!".into(), Some(&about), Some(&dest))
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(
        err,
        "A piece of app did not arrive whole, so nothing was copied. Send it again from the start."
    );
    assert!(names(&h.paths.project_send_in_dir()).is_empty() && !dest.exists());

    // Total differs from `about.size`.
    let err = h
        .client
        .project_take("short", 0, true, encode(b"1234"), Some(&about), Some(&dest))
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(err, "app did not arrive whole, so nothing was copied. Send it again from the start.");
    assert!(names(&h.paths.project_send_in_dir()).is_empty() && !dest.exists());

    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_put_into_a_folder_that_holds_something() {
    let h = start("send-occupied").await;
    let occupied = h.scratch().join("occupied");
    std::fs::create_dir_all(&occupied).unwrap();
    std::fs::write(occupied.join("mine.txt"), "keep me").unwrap();

    let about = ProjectSent { name: "occupied".into(), git: true, size: 5, ..Default::default() };
    let err = h
        .client
        .project_take("occ-1", 0, true, encode(b"12345"), Some(&about), Some(&occupied))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains(&occupied.display().to_string()), "{err}");
    assert!(err.contains("is already there and holds something"), "{err}");
    assert_eq!(std::fs::read_to_string(occupied.join("mine.txt")).unwrap(), "keep me");
    assert!(names(&h.paths.project_send_in_dir()).is_empty());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_that_is_given_up_leaves_nothing() {
    let h = start("send-cancel").await;
    let into = h.scratch().join("cancelled");
    let about = ProjectSent { name: "cancelled".into(), git: true, size: 20, ..Default::default() };
    h.client
        .project_take("cancel-1", 0, false, encode(b"0123456789"), Some(&about), Some(&into))
        .await
        .unwrap();
    assert_eq!(names(&h.paths.project_send_in_dir()), ["cancel-1"]);

    h.client.project_clone_cancel("cancel-1").await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !names(&h.paths.project_send_in_dir()).is_empty() {
        assert!(Instant::now() < deadline, "cancelled copy's file was not removed");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let err = h
        .client
        .project_take("cancel-1", 1, true, encode(b"0123456789"), None, None)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("did not arrive"), "{err}");
    assert!(!into.exists());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_is_no_project_ends_in_a_sentence() {
    let mut h = start("send-garbage").await;
    let into = h.scratch().join("garbage");
    let garbage = b"this is definitely not a git bundle at all";
    let about =
        ProjectSent { name: "garbage".into(), git: true, size: garbage.len() as u64, ..Default::default() };

    let id = "garbage-1";
    let dest = h.client.project_take(id, 0, true, encode(garbage), Some(&about), Some(&into)).await.unwrap();
    assert_eq!(dest, into);

    let (_, done, error) = clone_end(&mut h, id).await;
    assert_eq!(done, None);
    let error = error.expect("an error");
    assert!(error.starts_with("Octet could not unpack"), "{error}");
    assert!(!into.exists());
    no_half_made_clone(&h.scratch());
    assert!(names(&h.paths.project_send_in_dir()).is_empty());
    assert!(names(&h.paths.root().join("clone")).is_empty());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_that_goes_quiet_is_deleted() {
    let h = start("send-quiet").await;
    let into = h.scratch().join("quiet-proj");
    let about = ProjectSent { name: "quiet-proj".into(), git: true, size: 20, ..Default::default() };
    h.client
        .project_take("quiet-1", 0, false, encode(b"0123456789"), Some(&about), Some(&into))
        .await
        .unwrap();
    assert_eq!(names(&h.paths.project_send_in_dir()), ["quiet-1"]);

    let deadline = Instant::now() + Duration::from_secs(20);
    while !names(&h.paths.project_send_in_dir()).is_empty() {
        assert!(Instant::now() < deadline, "the quiet copy was never deleted");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let err = h
        .client
        .project_take("quiet-1", 1, true, encode(b"0123456789"), None, None)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("did not arrive"), "{err}");
    assert!(!into.exists());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_capability_is_said() {
    let h = start("send-cap").await;
    assert!(h.client.can("project_send"), "engine hello does not list project_send");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_is_packed_here_and_unpacked_there() {
    let mut h = start("pack-roundtrip").await;
    let folder_name = format!("pack-proj-{}", octet_core::new_id());
    let (src, blob) = make_sample_repo(&h, &folder_name);

    // Nested repository without commits inside it: left out with a said line.
    let nested = src.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    git(&nested, &["init", "--quiet", "--initial-branch=main"]);
    std::fs::write(nested.join("inside.txt"), "nested\n").unwrap();

    let id = h.client.project_pack(&src).await.unwrap();
    assert!(is_plain(&id), "pack id not plain: {id}");
    assert!(id.starts_with("pk"), "pack id should start with pk: {id}");

    let (said, about, error) = pack_end(&mut h, &id).await;
    assert_eq!(error, None);
    let about = about.expect("pack about");
    assert!(about.git);
    assert_eq!(about.branch.as_deref(), Some("main"));
    assert_eq!(about.origin.as_deref(), Some("https://github.com/me/sample.git"));
    let pack_file = h.paths.project_pack_file(&id);
    assert_eq!(about.size, std::fs::metadata(&pack_file).unwrap().len());
    assert!(said.iter().any(|line| line == "Packing…"), "{said:?}");
    let nested_line = format!("nested is a project of its own inside {folder_name}, so it was not copied.");
    assert!(said.iter().any(|line| line == &nested_line), "{said:?}");
    assert!(
        !h.paths.project_send_out_dir().join(format!("{id}.work")).exists(),
        "temporary work folder left behind"
    );

    // Send that very file to the same engine into a scratch folder and check it.
    let dest = h.scratch().join("dest-roundtrip");
    let take_id = "take-roundtrip-1";
    let returned = send_pack(&h.client, take_id, &pack_file, &about, Some(&dest)).await.unwrap();
    assert_eq!(returned, dest);

    let (unpack_said, done, unpack_err) = clone_end(&mut h, take_id).await;
    assert_eq!((done.as_deref(), unpack_err.as_deref()), (Some(dest.as_path()), None));
    assert!(unpack_said.iter().any(|line| line == "Unpacking…"), "{unpack_said:?}");

    let status = git(&dest, &["status", "--porcelain"]);
    assert!(status.contains("M tracked.txt"), "{status:?}");
    assert!(status.contains("?? new.txt"), "{status:?}");
    assert!(status.contains("?? blob.bin"), "{status:?}");
    assert_eq!(std::fs::read(dest.join("blob.bin")).unwrap(), blob, "binary file must arrive byte for byte");
    assert!(!dest.join("ignored.log").exists());
    assert!(!dest.join("nested").exists());
    assert_eq!(std::fs::read_to_string(dest.join("LOCAL.md")).unwrap(), "local notes\n");
    assert_eq!(git(&dest, &["remote", "get-url", "origin"]), "https://github.com/me/sample.git");
    no_half_made_clone(&h.scratch());

    // Drop the pack and wait for its file to disappear.
    h.client.project_pack_drop(&id).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !names(&h.paths.project_send_out_dir()).is_empty() {
        assert!(Instant::now() < deadline, "dropped pack file was not removed");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!pack_file.exists());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_that_is_not_there_ends_in_a_sentence() {
    let mut h = start("pack-missing").await;
    let missing = h.scratch().join("no-such-project");
    let id = h.client.project_pack(&missing).await.unwrap();
    let (_, about, error) = pack_end(&mut h, &id).await;
    assert!(about.is_none());
    let error = error.expect("expected an error");
    assert_eq!(error, format!("The folder {} is not there.", missing.display()));
    assert!(names(&h.paths.project_send_out_dir()).is_empty());

    // A relative path is refused at once.
    let err = h.client.project_pack(Path::new("rel/project")).await.unwrap_err().to_string();
    assert_eq!(err, "rel/project is not the whole path of a folder.");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plain_folder_is_packed_too() {
    let mut h = start("pack-plain").await;
    let plain = h.scratch().join("plain-notes");
    std::fs::create_dir_all(plain.join("sub")).unwrap();
    std::fs::write(plain.join("hello.txt"), "just files\n").unwrap();
    std::fs::write(plain.join("sub").join("more.txt"), "inside sub\n").unwrap();

    let id = h.client.project_pack(&plain).await.unwrap();
    let (_, about, error) = pack_end(&mut h, &id).await;
    assert_eq!(error, None);
    let about = about.expect("pack about");
    assert!(!about.git);

    let dest = h.scratch().join("plain-unpacked");
    let pack_file = h.paths.project_pack_file(&id);
    send_pack(&h.client, "take-plain-1", &pack_file, &about, Some(&dest)).await.unwrap();
    let (_, done, unpack_err) = clone_end(&mut h, "take-plain-1").await;
    assert_eq!((done.as_deref(), unpack_err.as_deref()), (Some(dest.as_path()), None));
    assert_eq!(std::fs::read_to_string(dest.join("hello.txt")).unwrap(), "just files\n");
    assert_eq!(std::fs::read_to_string(dest.join("sub").join("more.txt")).unwrap(), "inside sub\n");
    assert!(!dest.join(".git").exists());

    h.client.project_pack_drop(&id).await.unwrap();
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pack_nobody_fetches_is_deleted() {
    let mut h = start("pack-expire").await;
    let folder = h.scratch().join("expire-proj");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("a.txt"), "hello\n").unwrap();

    let id = h.client.project_pack(&folder).await.unwrap();
    let (_, about, error) = pack_end(&mut h, &id).await;
    assert!(about.is_some() && error.is_none());
    assert_eq!(names(&h.paths.project_send_out_dir()), [id.as_str()]);

    // Dropping an unknown id or a non-plain id answers ok and deletes nothing.
    h.client.project_pack_drop("pk-unknown").await.unwrap();
    h.client.project_pack_drop("../x").await.unwrap();
    assert_eq!(names(&h.paths.project_send_out_dir()), [id.as_str()]);

    // After keep time (6 s) passes, the pack file is removed.
    let deadline = Instant::now() + Duration::from_secs(20);
    while !names(&h.paths.project_send_out_dir()).is_empty() {
        assert!(Instant::now() < deadline, "unfetched pack was never deleted");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn dropping_a_pack_twice_is_fine() {
    let mut h = start("pack-drop-twice").await;
    let folder = h.scratch().join("drop-twice-proj");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("a.txt"), "hello\n").unwrap();

    let id = h.client.project_pack(&folder).await.unwrap();
    let (_, about, error) = pack_end(&mut h, &id).await;
    assert!(about.is_some() && error.is_none());

    h.client.project_pack_drop(&id).await.unwrap();
    h.client.project_pack_drop(&id).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !names(&h.paths.project_send_out_dir()).is_empty() {
        assert!(Instant::now() < deadline, "dropped pack file was not removed");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    h.finish().await;
}
