//! The runner's connection to the engine.
//!
//! The engine may disappear at any time (an update replaces it, or it is
//! stopped) while the thread keeps working. This task keeps reconnecting in
//! the background and tells the runner when the connection comes and goes.

use std::time::Duration;

use octet_core::ipc::{self, Conn};
use octet_core::proto::{Hello, Role, RunnerCommand, RunnerMessage, Welcome};
use tokio::sync::{mpsc, oneshot};

pub enum LinkEvent {
    Connected,
    Disconnected,
    Command(RunnerCommand),
}

pub enum Out {
    Message(RunnerMessage),
    /// Answered once everything sent before it has been written (or dropped
    /// because there is no engine).
    Flush(oneshot::Sender<()>),
    /// The runner is leaving. It may take a moment to end (it stops the
    /// vendor's program first), and meanwhile it must not say hello to an
    /// engine that starts: that engine would hand it the thread's next
    /// commands, and they would be lost with it. A connection it has stays
    /// until the end, so that its last words get there.
    Leaving,
}

const RETRY: Duration = Duration::from_millis(500);

pub async fn run(
    addr: String,
    thread: String,
    events: mpsc::UnboundedSender<LinkEvent>,
    mut out: mpsc::UnboundedReceiver<Out>,
) {
    let mut delay = Duration::ZERO;
    let mut leaving = false;
    loop {
        // While there is no engine nobody is watching live, and everything
        // that matters is in the event log, so outgoing messages are dropped.
        let conn = 'connect: loop {
            if leaving {
                match out.recv().await {
                    None => return,
                    Some(Out::Flush(done)) => {
                        let _ = done.send(());
                    }
                    Some(Out::Message(_) | Out::Leaving) => {}
                }
                continue;
            }
            let attempt = try_connect(&addr, &thread, delay);
            tokio::pin!(attempt);
            loop {
                tokio::select! {
                    message = out.recv() => match message {
                        None => return,
                        Some(Out::Flush(done)) => { let _ = done.send(()); }
                        Some(Out::Message(_)) => {}
                        Some(Out::Leaving) => {
                            leaving = true;
                            continue 'connect;
                        }
                    },
                    result = &mut attempt => match result {
                        Ok(conn) => break 'connect conn,
                        Err(_) => {
                            delay = RETRY;
                            break;
                        }
                    },
                }
            }
        };
        delay = RETRY;

        if events.send(LinkEvent::Connected).is_err() {
            return;
        }
        let Conn { mut reader, mut writer } = conn;
        loop {
            tokio::select! {
                incoming = reader.read::<RunnerCommand>() => match incoming {
                    Ok(Some(Ok(command))) => {
                        if events.send(LinkEvent::Command(command)).is_err() {
                            return;
                        }
                    }
                    // A command from a newer engine that this build does not know.
                    Ok(Some(Err(err))) => eprintln!("ignoring a command this version does not understand: {err}"),
                    Ok(None) | Err(_) => break,
                },
                message = out.recv() => match message {
                    None => return,
                    Some(Out::Flush(done)) => { let _ = done.send(()); }
                    Some(Out::Leaving) => leaving = true,
                    Some(Out::Message(message)) => {
                        if writer.write(&message).await.is_err() {
                            break;
                        }
                    }
                },
            }
        }
        if events.send(LinkEvent::Disconnected).is_err() {
            return;
        }
    }
}

async fn try_connect(addr: &str, thread: &str, delay: Duration) -> std::io::Result<Conn> {
    tokio::time::sleep(delay).await;
    let mut conn = ipc::connect(addr).await?;
    conn.writer
        .write(&Hello {
            role: Role::Runner,
            version: octet_core::version().to_string(),
            protocol: octet_core::PROTOCOL,
            thread: Some(thread.to_string()),
            terminal: None,
            background: false,
        })
        .await?;
    let welcome = tokio::time::timeout(Duration::from_secs(5), conn.reader.read::<Welcome>()).await;
    match welcome {
        Ok(Ok(Some(Ok(_)))) => Ok(conn),
        _ => Err(std::io::Error::other("the engine did not answer")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use octet_core::paths::Paths;

    /// A runner on its way out does not connect to an engine that starts
    /// meanwhile (it would be handed work it never does), and what it
    /// flushes is still answered.
    #[tokio::test]
    async fn a_leaving_runner_does_not_connect_again() {
        let home = std::env::temp_dir().join(format!("octet-link-{}", octet_core::new_id()));
        std::fs::create_dir_all(&home).unwrap();
        let addr = Paths::at(&home).socket();
        let (events, mut seen) = mpsc::unbounded_channel();
        let (out, rx) = mpsc::unbounded_channel();
        tokio::spawn(run(addr.clone(), "t".into(), events, rx));
        out.send(Out::Leaving).unwrap();
        // The engine starts after the runner began to leave.
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut listener = ipc::Listener::bind(&addr).unwrap();
        let accepted = tokio::time::timeout(RETRY * 4, listener.accept()).await;
        assert!(accepted.is_err(), "a leaving runner connected again");
        let (done, flushed) = oneshot::channel();
        out.send(Out::Flush(done)).unwrap();
        flushed.await.unwrap();
        assert!(seen.try_recv().is_err(), "it said it was connected");
        drop(listener);
        let _ = std::fs::remove_dir_all(&home);
    }
}
