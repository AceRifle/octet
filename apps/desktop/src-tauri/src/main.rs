//! The Octet desktop app.
//!
//! Like the terminal screen, the app is only a window onto the engine:
//! closing it stops nothing, and it can be replaced by a newer version of
//! itself at any time. Everything a thread does happens in the engine and the
//! runners, which are the `octet` program this app is packaged with.

// No console window behind the app.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod attach;
mod bridge;
mod commands;
mod connect;
mod project_send;
mod setup;
mod typed;
mod voice;

use std::sync::Arc;

use octet_core::paths::Paths;
use tauri::{Emitter, Manager};

use crate::bridge::Bridge;

/// Passed to the installed app by a freshly set-up copy: a window that is
/// still open belongs to the previous version and makes way.
const FRESH: &str = "--fresh";
/// `--after <pid>`: start once that process has gone (used when the app
/// restarts itself, so the two never overlap).
const AFTER: &str = "--after";

fn main() {
    let paths = match Paths::resolve() {
        Ok(paths) => paths,
        Err(err) => return setup::fatal(&format!("{err:#}")),
    };
    let args: Vec<String> = std::env::args().skip(1).collect();

    // An update runs the new version's file this way: install, open nothing.
    if args.first().map(String::as_str) == Some("__setup") {
        let code = match setup::install(&paths) {
            Ok(()) => 0,
            Err(err) => {
                eprintln!("octet: {err:#}");
                1
            }
        };
        std::process::exit(code);
    }

    // "Uninstall" in Windows' list of installed apps runs the app this way.
    if args.first().map(String::as_str) == Some("__uninstall") {
        return setup::uninstall_asked(&paths);
    }

    // Reopened by a copy that is closing (after an update): let it finish
    // first, so that its old file can be cleared away and there is one window.
    if let Some(pid) = args.iter().position(|arg| arg == AFTER).and_then(|at| args.get(at + 1)) {
        if let Ok(pid) = pid.parse() {
            setup::wait_for_exit(pid);
        }
    }
    match setup::on_start(&paths) {
        Ok(setup::Start::Stay) => {}
        Ok(setup::Start::HandedOver) => return,
        Err(err) => return setup::fatal(&format!("Octet could not set itself up.\n\n{err:#}")),
    }

    // Dictation: the speech helper is the `octet` program beside this app.
    let voice =
        Arc::new(voice::Voice::new(octet_core::proc::current_binary(&paths), paths.root().to_path_buf()));
    let bridge = Arc::new(Bridge::new(paths));
    let mut builder = tauri::Builder::default();
    // One window per person. A development build may run beside the
    // installed app, so it does not take part.
    if !cfg!(debug_assertions) {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if args.iter().any(|arg| arg == FRESH) {
                // A newer version was just installed over this one.
                bridge::restart(app);
            } else if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }));
    }
    let started = builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(bridge.clone())
        .manage(Arc::new(attach::Handed::default()))
        .manage(Arc::new(octet_window::elsewhere::Pictures::default()))
        .manage(Arc::new(project_send::Sending::default()))
        .manage(voice)
        // Files dropped on the window: the page is told about them by the
        // window itself; here they are remembered as handed over, so that
        // the pictures among them can be shown.
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) = event {
                window.state::<Arc<attach::Handed>>().note(paths);
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::request,
            commands::capabilities,
            commands::port_forward_start,
            commands::port_forward_stop,
            commands::connect_info,
            commands::connect_join,
            commands::connect_leave,
            commands::connect_devices,
            commands::connect_remove_device,
            commands::connect_pair,
            commands::connect_let_in,
            commands::connect_refuse,
            commands::connect_gate,
            commands::draw_attention,
            commands::connect_probe,
            commands::connect_shared,
            commands::connect_shared_use,
            commands::connect_shared_drop,
            commands::app_info,
            commands::ready,
            commands::window_buttons,
            commands::pick_folder,
            commands::classify_paths,
            commands::sign_in,
            commands::open_external,
            commands::open_folder,
            commands::open_path,
            commands::add_api_account,
            commands::add_github_token_account,
            commands::server_add,
            commands::server_unlock,
            commands::secret_add,
            commands::secret_set,
            commands::secret_unlock,
            commands::secret_ask_once,
            commands::secret_passphrase,
            commands::pick_key_file,
            commands::save_text_file,
            commands::clipboard_text,
            commands::save_image,
            commands::copy_image,
            commands::save_screenshot,
            commands::show_screenshot,
            commands::update_check,
            commands::update_install,
            commands::uninstall,
            attach::save_attachment,
            attach::pick_files,
            attach::read_image,
            attach::open_attached,
            attach::attach_to,
            project_send::send_project,
            project_send::send_project_stop,
            attach::save_mcp_server,
            attach::remove_mcp_server,
            voice::voice_models,
            voice::voice_download,
            voice::voice_cancel_download,
            voice::voice_remove,
            voice::voice_transcribe,
            voice::voice_stop,
            voice::voice_cloud_models,
            voice::voice_transcribe_cloud,
        ])
        .setup(move |app| {
            // Connect: the page is told through two events, and this
            // computer's own engine stays the one the bridge keeps.
            let window = app.handle().clone();
            let tell: octet_window::Tell = Arc::new(move |told| {
                let _ = match told {
                    octet_window::Told::Connect(info) => window.emit("octet:connect", *info),
                    octet_window::Told::Remote(said) => window.emit("octet:remote", said),
                    octet_window::Told::Upload { id, sent, size } => window
                        .emit("octet:upload", serde_json::json!({ "id": id, "sent": sent, "size": size })),
                };
            });
            let (linked, owner) = octet_window::Connect::new(
                Arc::new(connect::Disk::new(bridge.paths.clone())),
                bridge.clone(),
                tell,
                octet_window::Options::default(),
            );
            app.manage(linked);
            tauri::async_runtime::spawn(owner);
            bridge::start(app.handle().clone(), bridge.clone());
            #[cfg(target_os = "macos")]
            {
                use tauri::menu::{Menu, PredefinedMenuItem, Submenu};
                // macOS WKWebView requires a native Edit menu for Cmd+C / Cmd+V /
                // Cmd+X / Cmd+A / Cmd+Z shortcuts to work in inputs and terminals.
                let app_menu = Submenu::with_items(
                    app,
                    "Octet",
                    true,
                    &[
                        &PredefinedMenuItem::about(app, None, None)?,
                        &PredefinedMenuItem::separator(app)?,
                        &PredefinedMenuItem::hide(app, None)?,
                        &PredefinedMenuItem::hide_others(app, None)?,
                        &PredefinedMenuItem::show_all(app, None)?,
                        &PredefinedMenuItem::separator(app)?,
                        &PredefinedMenuItem::quit(app, None)?,
                    ],
                )?;
                let edit_menu = Submenu::with_items(
                    app,
                    "Edit",
                    true,
                    &[
                        &PredefinedMenuItem::undo(app, None)?,
                        &PredefinedMenuItem::redo(app, None)?,
                        &PredefinedMenuItem::separator(app)?,
                        &PredefinedMenuItem::cut(app, None)?,
                        &PredefinedMenuItem::copy(app, None)?,
                        &PredefinedMenuItem::paste(app, None)?,
                        &PredefinedMenuItem::select_all(app, None)?,
                    ],
                )?;
                let window_menu = Submenu::with_items(
                    app,
                    "Window",
                    true,
                    &[
                        &PredefinedMenuItem::minimize(app, None)?,
                        &PredefinedMenuItem::maximize(app, None)?,
                        &PredefinedMenuItem::separator(app)?,
                        &PredefinedMenuItem::close_window(app, None)?,
                    ],
                )?;
                let menu = Menu::with_items(app, &[&app_menu, &edit_menu, &window_menu])?;
                app.set_menu(menu)?;
            }
            #[cfg(windows)]
            if let Some(window) = app.get_webview_window("main") {
                voice::allow_own_microphone(&window);
                // No title bar of Windows' own: the page's top bars are the
                // window's bar, and the page draws minimize, maximize and
                // close (`commands::window_buttons`). The shadow stays, so
                // Windows 11 still rounds the corners, draws the thin border
                // and lets the edges be dragged. The window is still hidden
                // here (`ready` shows it), so no title bar ever flashes up.
                let _ = window.set_decorations(false);
                let _ = window.set_shadow(true);
            }
            Ok(())
        })
        .run(tauri::generate_context!());
    if let Err(err) = started {
        setup::fatal(&format!("Octet could not open its window.\n\n{err}"));
    }
}
