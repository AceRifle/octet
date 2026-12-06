//! The small web servers of the tests (stand-ins for GitHub, a speech
//! service, sites for the browser).
//!
//! A server reads a request through the stream itself, never a `try_clone`
//! of it: on Windows that copy is a handle every program the test starts
//! meanwhile inherits, and the end of such a program (killed or not) resets
//! the connection, throwing away what the client has not read yet.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::time::Duration;

/// The end of an answer of a server that closes after one: all of it sent,
/// the sending side shut, and the client's own close waited for (10 s at
/// most), so that nothing it has not read yet is thrown away.
pub fn finish(stream: &TcpStream) {
    let mut stream = stream;
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Write);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut rest = [0u8; 1024];
    while matches!(stream.read(&mut rest), Ok(read) if read > 0) {}
}
