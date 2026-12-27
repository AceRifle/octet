//! Octet's engine: the local background coordinator, its storage, and the
//! client that windows use to reach it.

mod autostart;
mod awake;
pub mod client;
mod notify;
pub mod programs;
mod server;
mod ssh;
mod stayon;
mod store;
mod workspace_pack;

pub use autostart::forget as forget_start_with_computer;
pub use client::{
    connect, connect_existing, quit_all, stop_engine, BrowserAddress, Client, NewAccount, NewThread,
    Notifications, Updated,
};
/// The notification the alerts use, for the app's own window too (a device
/// that asks to come into Connect).
pub use notify::show as show_notification;
pub use server::{serve, serve_staying, serve_waiting, DEFAULT_TITLE};
pub use stayon::forget as forget_stay_on;
pub use stayon::{connect_service, run_connect_service, set_connect_service, ConnectService, Registered};
