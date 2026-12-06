//! Dictation: turning what was said into text, on this computer.
//!
//! The app records; a helper process (`octet __transcribe`, the loop in
//! [`helper`]) turns the sound into text; [`client`] is how the app talks
//! to that helper. The rules:
//!
//! - **A computer's own dictation: the sound and the text never go through
//!   the engine, its protocol, a log or the disk.** They travel between the
//!   app and the helper over the helper's own input and output, and nowhere
//!   else. A machine never sends its own recordings through its engine.
//! - **A window that cannot turn speech into text itself (a phone), and only
//!   such a window**, hands its recording through Connect to **one** of the
//!   person's machines, in pieces (the engine's `dictation` requests). There
//!   it is held **in memory only**, beside the engine's loop (never in the
//!   loop's own work, never on the disk, never in a log, the event log or
//!   the mirror), for as long as it takes to hand it to the speech helper or
//!   the service, and dropped then, whatever the answer, and after two
//!   minutes in which nothing was heard of it. The text goes back as the
//!   answer to that one request and is kept nowhere.
//! - **Speech models come only from the fixed list in [`models`].** Each is
//!   pinned by its checksum, checked after it was downloaded ([`download`])
//!   and again before it is loaded; a file that does not match is never
//!   loaded. (A file that passed is not read whole again while its size and
//!   its time of change stay the same: `models::checked`.)
//! - **The speech engine sits behind one small interface** ([`engine`]),
//!   and is only compiled in with the feature `engine`. It runs in the
//!   helper, never in the app or the engine: a helper that hangs is stopped
//!   and started again without taking anything else down.
//! - **The person's own words are written their way** ([`words`]), whatever
//!   the model made of them.
//!
//! A person can instead choose a service on the internet ([`cloud`]): then
//! the recording goes to that one service, with the key of one of their own
//! API-key accounts, and to nobody else; never to a log or the disk, and on
//! a computer not through the engine. (For a phone, the machine that holds
//! the account sends it, with the key read there for that one request: a
//! key never leaves its machine.)
//!
//! What both the Windows app and an engine do for dictation is here, once:
//! the recording unpacked ([`recording`]), the list of models
//! ([`models::listed`]), which account a service may be given
//! ([`cloud::usable`]).

pub mod client;
pub mod cloud;
pub mod download;
pub mod engine;
pub mod helper;
pub mod models;
pub mod recording;
pub mod words;
