//! Octet Connect: a hub on the user's own server that their computers and
//! windows connect outward to, so that a thread on one computer can be
//! driven from another.
//!
//! This crate knows Octet's protocol types (`octet-core`) but not the
//! engine, the accounts or the key store: whoever uses it hands the keys
//! in (they are kept by `octet_accounts::secrets::connect_key`).
//!
//! How the pieces are used:
//!
//! - **On the server.** Make a key ([`PrivateKey::new`]), keep its text in
//!   the key store, write `hub.json` ([`files::write_hub`]: port, name, the
//!   key's public half) and run the hub: [`hub::serve`] (or [`hub::start`],
//!   which gives a handle with the port that was taken). It listens on
//!   127.0.0.1 only. Commands on the same computer talk to it over its
//!   admin line: [`admin::ask`] with a [`admin::Question`] (`status`,
//!   `pair`, `devices`, `remove`, `add_machine`, `set_address`, `stop`,
//!   `shared`, `shared_use`, `shared_drop`, `publish`, `unpublish`).
//! - **A public name** (`octet connect publish`): the hub is handed a
//!   [`tunnel::Tunnel`] in [`HubOptions::tunnel`] and runs it while
//!   `hub.json` says what is published ([`files::Cloudflare`]);
//!   [`outside::check`] tries the public address from outside the way a
//!   device would, up to the hub's signed challenge, and stops there.
//! - **Joining.** `pair` gives a link. On the new device:
//!   [`Invite::parse`], a new [`PrivateKey`], [`client::join`]; then keep
//!   the key in the key store and what the hub said in `joined.json`
//!   ([`client::JoinedAs::record`], [`files::write_joined`]).
//! - **Staying connected.** A joined device runs one [`Session`] per kind
//!   of connection it needs ([`SessionOptions::new`] from `joined.json`
//!   and the key): as [`Kind::Machine`] for the computer's link, as
//!   [`Kind::Window`] for an app or a terminal. The session reconnects by
//!   itself; [`Session::state`] is what to show, [`Session::probe`] is for
//!   "the computer woke" and "the network changed".
//! - **A window** calls [`Session::open`] with a machine's device id and
//!   gets a [`Channel`]: the machine's engine `Welcome`, a way to send
//!   `UiFrame`s and the stream of `EngineFrame`s (as JSON text), and the
//!   reason when it closes. [`Session::ask`] is for `devices`,
//!   `remove_device` and `pair` from a device that may do everything.
//! - **A window that stays** (the app) keeps a [`Remote`] per machine
//!   instead of a bare channel: [`Remote::start`] with the session and the
//!   machine's device id gives the `Remote` and a stream of
//!   [`RemoteEvent`]s (`Up` with the engine's `Welcome`, `Down` with a
//!   sentence, `Notify` for everything the engine says unasked). It opens
//!   the channel again whenever it closes and the machine is there, and
//!   [`Remote::request`] sees a request through: it waits while the
//!   machine cannot be reached, is sent again after a reconnect when that
//!   is safe (it only reads, or went out under a `request_id` to an engine
//!   that lists `request_ids`), and fails with a sentence when the
//!   machine has stayed away for two minutes in one stretch (while the
//!   connection is up a request waits as long as the engine takes). After every `Up` the owner subscribes to its threads and
//!   attaches to its terminals again: those belong to one connection. A
//!   command that runs once (`octet --on`) uses a bare channel instead and
//!   says when the connection is lost. A machine that is off, or set to
//!   only keep a copy, is opened too when Connect holds a copy of its
//!   conversations: `Up` then carries a `Welcome` whose capabilities are
//!   `["mirror"]`, and that is how the owner tells a copy from the machine.
//!   When the machine can answer itself again the hub closes the copy's
//!   connection and the `Remote` opens the machine at once: the owner gets
//!   `Down` with the hub's sentence ("‹PC› is on again.") and then `Up`
//!   with the machine's own `Welcome`, and subscribes again as after every
//!   `Up`. What the copy refused was answered: it is never sent to the
//!   machine afterwards.
//! - **A machine's link** takes [`Session::incoming`]: each is a window
//!   (its device id, name and rights) to accept with the engine's
//!   `Welcome` or to refuse with a sentence. Accepting gives the same
//!   kind of [`Channel`].
//!
//! - **The link itself** is [`link::run`], started by the engine as
//!   `octet __link` on a computer that joined as a machine: it keeps that
//!   session, gives every window that comes in a connection of its own to
//!   this computer's engine, and holds every request to what that device
//!   may do (`Request::access`, the device's rights and the computer's own
//!   switch `Settings::connect`). What it is doing is in `connect/link.json`
//!   ([`link::read_status`]).
//!
//! - **The copy of every conversation** (the mirror). A hub says in its
//!   `welcome` that it keeps one (`capabilities: ["mirror"]`). A machine's
//!   link then lists its threads and sends their stored events as they
//!   stand in the threads' own files (`follow.rs`; [`Session::mirror`] is
//!   the session's side of it), and the hub stores them under
//!   `connect/mirror/<machine>/<thread>/` ([`mirror`]): what a machine has
//!   can then be read while that machine is off. The copy of a device that
//!   is removed is deleted.
//! - **Reading the copy.** A window's `open` to a machine that is not
//!   connected, or that said it only keeps a copy (`mirror_only`: its link
//!   says so at every connect and whenever `Settings::connect` changes), is
//!   answered by the hub itself when it holds a copy of that machine: with
//!   a `Welcome` whose capabilities are exactly `["mirror"]`, the version
//!   the machine last said, and no process id. Behind that channel is a
//!   task of the hub (`copy.rs`) that answers `thread_list`,
//!   `thread_subscribe`, `thread_unsubscribe`, `search` and `mark_read`
//!   (which does nothing) from the mirror's files, the way the machine's
//!   engine would (the search is `octet_core::search`, the engine's own),
//!   and says what is stored meanwhile as the engine's notifications
//!   (`thread` for every changed summary, `event` for subscribed threads).
//!   Everything else is answered with one sentence. Any device that may
//!   come in may read a copy. Everyone is told which machines have one and
//!   which are closed ([`Machine::copy`], [`Machine::closed`]). The channel
//!   is closed with a sentence when the machine can answer itself again,
//!   when it is removed, and when the copy of a thread the window reads is
//!   thrown away to be sent again (the window opens again and asks each
//!   thread from the last number it holds).
//!
//! - **What the machines have in common** (the shared set: Model Profiles,
//!   switches, working rules, skills, agents, commands, own words). A hub
//!   says in its `welcome` that it holds it (`capabilities: ["shared"]`),
//!   under `connect/shared/` ([`shared`]): each item is `kind/name` with a
//!   content or deleted, a counter that goes up with every change the hub
//!   takes, the hash its machine gave, who changed it and when. A
//!   machine's link asks its own engine what it has (`SharedList`,
//!   `SharedGet`, `SharedApply`: `carry.rs`, behind a small trait) and
//!   carries changes both ways ([`Session::shared`] is the session's side:
//!   `shared_list`, `shared_get`, `shared_put` up; `shared_heads`,
//!   `shared_items`, `shared_put_done` down). It remembers per item the
//!   counter it last agreed on and its own hash then
//!   (`connect/shared.json`), which tells "changed here" from "changed
//!   there". When both changed, the later change wins and the other is
//!   kept beside it in the hub until a device that may do everything uses
//!   it or drops it ([`Ask::Shared`], `SharedUse`, `SharedDrop`; on the
//!   hub's own computer the same three as [`admin::Question`]s). A machine
//!   that meets the set for the first time brings what it has and
//!   overrides nothing. Only a machine connection of a device that may do
//!   everything, on a computer set to *everything*, takes part. A name
//!   that begins with a device's id and a dot is that device's own
//!   ([`shared::owner_of`]): only its machine may put it, and it is
//!   deleted when the device is removed. What the link has to say about
//!   it is in `link.json` ([`link::SharedStatus`]).
//! - **Secrets in the shared set** (API-key accounts and tool servers:
//!   `octet_core::shared::is_secret`). The engines seal them with the
//!   person's network key before they leave and open them when they
//!   arrive (`octet_accounts::sealed`); the hub only ever holds them
//!   sealed, and never the key. A hub that knows this says so in its
//!   `welcome` (`capabilities: ["grants"]`). The key is made by the link on
//!   the hub's own computer, and handed from machine to machine as a
//!   *grant*: the key sealed to one machine's own device key
//!   ([`grants`], [`keys::seal_to`]), which only that machine can open.
//!   The hub keeps the grants in `connect/grants.json` and tells each
//!   machine which key is current, its own grant, and which machines still
//!   wait for one (`grants` down; a holder answers with `grants` up). A new
//!   key ([`Ask::NewKey`], `octet connect new-key`) replaces every grant
//!   at once; content sealed with another key than the current one is
//!   refused. The link reads and keeps the key through a [`grants::Keeper`]
//!   it is handed (the key store).
//!
//! - **The phone app.** A hub that keeps the newest `Octet.apk` for the
//!   phones says so in its `welcome` (`capabilities: ["app"]`): the
//!   process that runs it (`octet __hub`) fetches it from a release and
//!   keeps it under `connect/app/` ([`app`]). Any device that may come in
//!   asks which version it keeps ([`Ask::App`]) and fetches it in pieces
//!   ([`Ask::AppPiece`]); the file is read off the hub's loop. The release
//!   signature is checked by [`app::verify_release`], the one check of a
//!   release file (`octet-update` uses it too).
//!
//! A channel belongs to one connection: when the connection to the hub is
//! lost, every channel closes with a reason, and after the session is up
//! again they are opened anew (a window then asks each thread for what
//! came after the last number it has).
//!
//! The messages are in [`wire`], the keys, the pairing link and addresses
//! in [`keys`], the three files in [`files`]; a pairing link as a QR code
//! (for a phone's camera), as squares and as a terminal draws it, in [`qr`].

pub mod admin;
pub mod app;
mod carry;
pub mod client;
mod copy;
pub mod files;
mod follow;
mod gate;
pub mod grants;
pub mod hub;
pub mod keys;
pub mod link;
pub mod mirror;
mod net;
pub mod outside;
pub mod qr;
pub mod remote;
pub mod shared;
pub mod tunnel;
pub mod wire;

#[cfg(test)]
mod tests;

/// One line of a log, for the hub and the link alike: the time, who says
/// it, and what. It goes to the error output, which whoever starts the
/// program sends to a file under `logs/`.
pub(crate) fn log_line(who: &str, line: std::fmt::Arguments<'_>) {
    eprintln!("[{}] {who}: {line}", chrono::Utc::now());
}

pub use client::{
    Alert, Backoff, Channel, FrameSender, HubGate, Incoming, JoinedAs, MirrorLine, MirrorSaid, Opener,
    Session, SessionOptions, SharedLine, SharedSaid, State, Waits,
};
pub use hub::{Hub, HubOptions};
pub use keys::{Address, Invite, PrivateKey};
pub use remote::{too_far_apart, Remote, RemoteEvent, RemoteEvents, RemoteOptions};
pub use wire::{
    Answer, Ask, Asking, Device, DeviceWaiting, Grant, KeyMachine, Kind, Machine, Rights, SharedHead,
    SharedKept, SharedOverview, Transport, Tries, You, PROTOCOL,
};
