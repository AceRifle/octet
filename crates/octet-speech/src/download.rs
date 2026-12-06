//! Fetching a speech model.
//!
//! A model arrives in a file ending in `.part` and only gets its real name
//! once every byte is there and the checksum matches the list; a note
//! beside it then says that it was checked (`models::checked`). A download
//! that was stopped carries on where it stopped.

use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use octet_core::paths::Paths;

use crate::models::{self, Model};

/// How a download ended, when nothing went wrong.
#[derive(Debug, PartialEq, Eq)]
pub enum Fetch {
    /// The model is there and checked.
    Done,
    /// It was stopped; what arrived is kept for next time.
    Cancelled,
}

const UNREACHABLE: &str = "Octet could not reach the place the speech model is downloaded from. \
                           Check your internet connection and try again.";
const NOT_WHOLE: &str = "The download of the speech model did not arrive whole. Try again.";
const STOPPED: &str = "The download of the speech model stopped part-way. \
                       Try again: it carries on where it stopped.";

/// How much is read at a time, and so how soon a cancel is noticed.
const CHUNK: usize = 64 * 1024;
/// Progress is reported at most this often (and once at the end).
const REPORT_EVERY: Duration = Duration::from_millis(100);

/// Fetch a model into `.octet/speech`, resumable, checked before it counts.
///
/// `progress` is told how many bytes are there and how many there will be,
/// at most about ten times a second and once at the end. Setting `cancel`
/// stops the download; what has arrived stays for next time.
pub fn download(
    paths: &Paths,
    model: &Model,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Fetch, String> {
    fetch(&model.url(), paths, model, cancel, progress)
}

/// `download`, from any address (the tests have a server of their own).
fn fetch(
    url: &str,
    paths: &Paths,
    model: &Model,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Fetch, String> {
    let folder = paths.speech_dir();
    let disk = |err: io::Error| format!("Octet could not write to the folder {}: {err}", folder.display());
    std::fs::create_dir_all(&folder).map_err(disk)?;
    let (file, part) = (models::file(paths, model), models::part(paths, model));

    if models::downloaded(paths, model) {
        if models::verified(&file, model).is_ok() {
            models::note_checked(paths, model);
            progress(model.bytes, model.bytes);
            return Ok(Fetch::Done);
        }
        // Not the model on the list: it is fetched again.
        remove(&file).map_err(disk)?;
    }

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(60))
        .build();
    // Asking for "the rest" can be refused when the part on disk makes no
    // sense to the server; then it is thrown away and fetched from the
    // start, once.
    let mut started_over = false;
    loop {
        let mut have = models::partly(paths, model);
        if have > model.bytes {
            remove(&part).map_err(disk)?;
            have = 0;
        }
        if have < model.bytes {
            let mut request = agent.get(url);
            if have > 0 {
                request = request.set("Range", &format!("bytes={have}-"));
            }
            let response = match request.call() {
                Ok(response) => response,
                Err(ureq::Error::Status(416, _)) if !started_over => {
                    started_over = true;
                    remove(&part).map_err(disk)?;
                    continue;
                }
                Err(ureq::Error::Status(code, _)) => {
                    return Err(format!(
                        "The place the speech model is downloaded from refused the download (answer {code}). \
                         Try again later."
                    ));
                }
                Err(ureq::Error::Transport(_)) => return Err(UNREACHABLE.into()),
            };
            // 206 with the right start: the rest, to be appended. Anything
            // else is the whole file from its first byte.
            let rest = have > 0
                && response.status() == 206
                && response
                    .header("Content-Range")
                    .is_none_or(|range| range.trim().starts_with(&format!("bytes {have}-")));
            if !rest {
                have = 0;
            }
            let mut output = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .append(rest)
                .truncate(!rest)
                .open(&part)
                .map_err(disk)?;
            let mut body = response.into_reader();
            let mut chunk = vec![0u8; CHUNK];
            let mut reported: Option<Instant> = None;
            loop {
                if cancel.load(Ordering::Relaxed) {
                    output.flush().map_err(disk)?;
                    return Ok(Fetch::Cancelled);
                }
                let read = match body.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(read) => read,
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => return Err(STOPPED.into()),
                };
                have += read as u64;
                if have > model.bytes {
                    // More than the model is long: not the file on the list.
                    drop(output);
                    remove(&part).map_err(disk)?;
                    return Err(NOT_WHOLE.into());
                }
                output.write_all(&chunk[..read]).map_err(disk)?;
                if reported.is_none_or(|at| at.elapsed() >= REPORT_EVERY) {
                    reported = Some(Instant::now());
                    progress(have, model.bytes);
                }
            }
            output.flush().map_err(disk)?;
            drop(output);
            if have < model.bytes {
                return Err(STOPPED.into());
            }
        }
        progress(model.bytes, model.bytes);
        if models::verified(&part, model).is_err() {
            remove(&part).map_err(disk)?;
            return Err(NOT_WHOLE.into());
        }
        std::fs::rename(&part, &file).map_err(disk)?;
        models::note_checked(paths, model);
        return Ok(Fetch::Done);
    }
}

/// Delete a file; one that is not there is fine.
fn remove(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::net::{Shutdown, TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::models::testing::*;

    /// What the little server of a test does with a request.
    #[derive(Clone, Copy)]
    enum Serves {
        /// Answers `Range` requests with the rest (206), others with it all.
        Ranges,
        /// Always answers with the whole file (200).
        Everything,
        /// Says the range cannot be had (416) when asked for one.
        RefusesRanges,
        /// Answers 404.
        Nothing,
    }

    /// A web server on this computer only, with one file. Returns its
    /// address and the `Range` each request carried (`None`: none).
    fn server(content: Vec<u8>, serves: Serves) -> (String, Arc<Mutex<Vec<Option<String>>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model.bin", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let record = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                // A client that hangs up half-way is nothing to stop for.
                let _ = answer(stream, &content, serves, &record);
            }
        });
        (url, asked)
    }

    fn answer(
        stream: TcpStream,
        content: &[u8],
        serves: Serves,
        record: &Mutex<Vec<Option<String>>>,
    ) -> io::Result<()> {
        // Read through the stream itself, never a `try_clone` of it: on
        // Windows that copy is a handle every program started meanwhile
        // inherits, and the end of such a program resets the connection.
        let mut reader = BufReader::new(&stream);
        let mut range = None;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                if name.eq_ignore_ascii_case("range") {
                    range = Some(value.trim().to_string());
                }
            }
        }
        record.lock().unwrap().push(range.clone());
        let from = range
            .as_deref()
            .and_then(|range| range.strip_prefix("bytes=")?.strip_suffix('-')?.parse::<usize>().ok());
        let mut stream = &stream;
        let head = |status: &str, length: usize, extra: &str| {
            format!("HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n{extra}\r\n")
        };
        match (serves, from) {
            (Serves::Nothing, _) => stream.write_all(head("404 Not Found", 0, "").as_bytes()),
            (Serves::RefusesRanges, Some(_)) => {
                stream.write_all(head("416 Range Not Satisfiable", 0, "").as_bytes())
            }
            (Serves::Ranges, Some(from)) if from < content.len() => {
                let extra =
                    format!("Content-Range: bytes {from}-{}/{}\r\n", content.len() - 1, content.len());
                stream.write_all(head("206 Partial Content", content.len() - from, &extra).as_bytes())?;
                stream.write_all(&content[from..])
            }
            _ => {
                stream.write_all(head("200 OK", content.len(), "").as_bytes())?;
                stream.write_all(content)
            }
        }?;
        finish(stream)
    }

    /// The end of an answer: all of it sent, the sending side shut, and the
    /// client's own close waited for (10 s at most), so that nothing it has
    /// not read yet is thrown away with the connection.
    fn finish(stream: &TcpStream) -> io::Result<()> {
        let mut stream = stream;
        stream.flush()?;
        stream.shutdown(Shutdown::Write)?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let mut rest = [0u8; 1024];
        while matches!(stream.read(&mut rest), Ok(read) if read > 0) {}
        Ok(())
    }

    /// Half a megabyte that is different everywhere.
    fn content() -> Vec<u8> {
        (0..500_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect()
    }

    fn never() -> AtomicBool {
        AtomicBool::new(false)
    }

    #[test]
    fn a_model_is_downloaded_checked_and_named() {
        let paths = home("whole");
        let content = content();
        let model = made_up("tiny", &content, &["en"], false);
        let (url, asked) = server(content.clone(), Serves::Ranges);
        let mut seen = Vec::new();
        let done = fetch(&url, &paths, model, &never(), &mut |have, of| seen.push((have, of)));
        assert_eq!(done, Ok(Fetch::Done));
        assert_eq!(std::fs::read(models::file(&paths, model)).unwrap(), content);
        assert!(!models::part(&paths, model).exists());
        assert!(models::downloaded(&paths, model));
        // It was checked when it arrived: the first load need not read it again.
        assert!(models::marker(&paths, model).exists());
        assert_eq!(*asked.lock().unwrap(), [None], "one request, for all of it");
        let of = content.len() as u64;
        assert_eq!(seen.last(), Some(&(of, of)));
        assert!(seen.iter().all(|(have, total)| have <= total && *total == of), "{seen:?}");
        assert!(seen.windows(2).all(|pair| pair[0].0 <= pair[1].0), "{seen:?}");

        // Asked again, nothing is fetched.
        assert_eq!(fetch(&url, &paths, model, &never(), &mut |_, _| {}), Ok(Fetch::Done));
        assert_eq!(asked.lock().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn a_stopped_download_carries_on_where_it_stopped() {
        let paths = home("resume");
        let content = content();
        let model = made_up("tiny", &content, &["en"], false);
        let (url, asked) = server(content.clone(), Serves::Ranges);

        // Stopped as soon as the first bytes are there.
        let cancel = never();
        let stopped = fetch(&url, &paths, model, &cancel, &mut |_, _| cancel.store(true, Ordering::Relaxed));
        assert_eq!(stopped, Ok(Fetch::Cancelled));
        assert!(!models::file(&paths, model).exists());
        let kept = models::partly(&paths, model);
        assert!(kept > 0 && kept < content.len() as u64, "{kept} bytes kept");
        assert_eq!(std::fs::read(models::part(&paths, model)).unwrap(), content[..kept as usize]);

        let done = fetch(&url, &paths, model, &never(), &mut |_, _| {});
        assert_eq!(done, Ok(Fetch::Done));
        assert_eq!(*asked.lock().unwrap(), [None, Some(format!("bytes={kept}-"))]);
        assert_eq!(std::fs::read(models::file(&paths, model)).unwrap(), content, "byte for byte");
        assert!(!models::part(&paths, model).exists());
        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn a_server_that_ignores_the_range_starts_from_zero() {
        let paths = home("ignored");
        let content = content();
        let model = made_up("tiny", &content, &["en"], false);
        std::fs::create_dir_all(paths.speech_dir()).unwrap();
        // A part from an earlier try (its bytes are right, but the server
        // sends everything again).
        std::fs::write(models::part(&paths, model), &content[..1234]).unwrap();
        let (url, asked) = server(content.clone(), Serves::Everything);
        assert_eq!(fetch(&url, &paths, model, &never(), &mut |_, _| {}), Ok(Fetch::Done));
        assert_eq!(*asked.lock().unwrap(), [Some("bytes=1234-".to_string())]);
        assert_eq!(std::fs::read(models::file(&paths, model)).unwrap(), content);
        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn a_part_the_server_refuses_or_that_is_too_long_is_thrown_away() {
        let content = content();
        let model = made_up("tiny", &content, &["en"], false);

        // Refused (416): thrown away, fetched from the start, once.
        let paths = home("refused");
        std::fs::create_dir_all(paths.speech_dir()).unwrap();
        std::fs::write(models::part(&paths, model), b"something else").unwrap();
        let (url, asked) = server(content.clone(), Serves::RefusesRanges);
        assert_eq!(fetch(&url, &paths, model, &never(), &mut |_, _| {}), Ok(Fetch::Done));
        assert_eq!(*asked.lock().unwrap(), [Some("bytes=14-".to_string()), None]);
        assert_eq!(std::fs::read(models::file(&paths, model)).unwrap(), content);
        let _ = std::fs::remove_dir_all(paths.root());

        // Longer than the model: thrown away without asking for the rest.
        let paths = home("too-long");
        std::fs::create_dir_all(paths.speech_dir()).unwrap();
        std::fs::write(models::part(&paths, model), vec![7u8; content.len() + 1]).unwrap();
        let (url, asked) = server(content.clone(), Serves::Ranges);
        assert_eq!(fetch(&url, &paths, model, &never(), &mut |_, _| {}), Ok(Fetch::Done));
        assert_eq!(*asked.lock().unwrap(), [None]);
        assert_eq!(std::fs::read(models::file(&paths, model)).unwrap(), content);
        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn a_download_that_does_not_match_leaves_nothing_behind() {
        let paths = home("mismatch");
        let content = content();
        let model = made_up("tiny", &content, &["en"], false);
        // The server has a file of the right size and the wrong content.
        let mut other = content.clone();
        other[4321] ^= 0x55;
        let (url, _) = server(other, Serves::Ranges);
        let err = fetch(&url, &paths, model, &never(), &mut |_, _| {}).unwrap_err();
        assert_eq!(err, "The download of the speech model did not arrive whole. Try again.");
        assert!(!models::file(&paths, model).exists());
        assert!(!models::part(&paths, model).exists());
        assert!(!models::marker(&paths, model).exists());
        assert!(!models::downloaded(&paths, model));
        let _ = std::fs::remove_dir_all(paths.root());

        // A file that is longer than the model is not kept either.
        let paths = home("longer");
        let mut longer = content.clone();
        longer.extend_from_slice(b"and more");
        let (url, _) = server(longer, Serves::Ranges);
        let err = fetch(&url, &paths, model, &never(), &mut |_, _| {}).unwrap_err();
        assert_eq!(err, "The download of the speech model did not arrive whole. Try again.");
        assert!(!models::file(&paths, model).exists() && !models::part(&paths, model).exists());
        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn a_model_on_disk_that_is_not_the_one_on_the_list_is_fetched_again() {
        let paths = home("replaced");
        let content = content();
        let model = made_up("tiny", &content, &["en"], false);
        std::fs::create_dir_all(paths.speech_dir()).unwrap();
        std::fs::write(models::file(&paths, model), vec![1u8; content.len()]).unwrap();
        let (url, asked) = server(content.clone(), Serves::Ranges);
        assert_eq!(fetch(&url, &paths, model, &never(), &mut |_, _| {}), Ok(Fetch::Done));
        assert_eq!(asked.lock().unwrap().len(), 1);
        assert_eq!(std::fs::read(models::file(&paths, model)).unwrap(), content);
        assert_eq!(models::checked(&paths, model), Ok(()));

        // A model that is there and right, without its note (put there by
        // hand, say): nothing is fetched, and the note is written.
        std::fs::remove_file(models::marker(&paths, model)).unwrap();
        assert_eq!(fetch(&url, &paths, model, &never(), &mut |_, _| {}), Ok(Fetch::Done));
        assert_eq!(asked.lock().unwrap().len(), 1);
        assert!(models::marker(&paths, model).exists());
        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn what_goes_wrong_is_said_in_a_sentence() {
        let paths = home("errors");
        let model = made_up("tiny", &content(), &["en"], false);

        // Nothing listens at this address at port 1:
        // the system never hands it out, and nothing listens
        // there. (A port bound and let go again may be another test's
        // by the time it is asked.)
        let url = "http://127.0.0.1:1/model.bin".to_string();
        let err = fetch(&url, &paths, model, &never(), &mut |_, _| {}).unwrap_err();
        assert!(
            err.starts_with("Octet could not reach the place the speech model is downloaded from."),
            "{err}"
        );
        assert!(err.ends_with("Check your internet connection and try again."), "{err}");

        let (url, _) = server(Vec::new(), Serves::Nothing);
        let err = fetch(&url, &paths, model, &never(), &mut |_, _| {}).unwrap_err();
        assert!(err.contains("refused the download (answer 404)"), "{err}");

        // The server ends the file early: what came stays for next time.
        let (url, _) = server(content()[..100_000].to_vec(), Serves::Ranges);
        let err = fetch(&url, &paths, model, &never(), &mut |_, _| {}).unwrap_err();
        assert!(err.contains("stopped part-way"), "{err}");
        assert_eq!(models::partly(&paths, model), 100_000);
        assert!(!models::file(&paths, model).exists());
        let _ = std::fs::remove_dir_all(paths.root());

        // The folder cannot be made: a file is in its place.
        let paths = home("no-folder");
        std::fs::write(paths.speech_dir(), b"in the way").unwrap();
        let err = fetch(&url, &paths, model, &never(), &mut |_, _| {}).unwrap_err();
        assert!(err.starts_with("Octet could not write to the folder "), "{err}");
        assert!(err.contains("speech"), "{err}");
        let _ = std::fs::remove_dir_all(paths.root());
    }
}
