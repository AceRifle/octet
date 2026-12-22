//! The phone's quiet line for notifications, called by the Kotlin
//! `ConnectService` through JNI (`Listener.kt`), outside Tauri and the page:
//! the service runs in a process of its own (`:listen`) that never starts
//! Tauri, and loads this library only for these three functions.
//!
//! `start` reads where the phone joined (`connect/joined.json` under the
//! app's data folder), takes the device's key as Kotlin opened it with the
//! key-store key (it is kept in memory only, never written anywhere), and
//! runs `octet_window::listen` on a runtime of its own, on a thread of its
//! own. What it hears goes back to Kotlin on that thread: `alert` (machine,
//! name, thread or null, title, text), `line` (up or not) and `stopped` (with
//! Connect's sentence). `probe` checks the line now (the network is back);
//! `stop` closes it. Nothing it hears is logged.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
use jni::sys::jstring;
use jni::{JNIEnv, JavaVM};
use octet_connect::{files, PrivateKey};
use octet_core::paths::Paths;
use octet_window::listen::{listen, Heard};
use octet_window::ThisDevice;
use tokio::sync::mpsc;

/// The line that runs: where it is told to check itself. Dropping it ends
/// the line's thread, and the line with it.
static RUNNING: Mutex<Option<mpsc::UnboundedSender<()>>> = Mutex::new(None);
/// Monotonic generation counter: a dying listener thread whose generation no
/// longer matches never fires a duplicate JNI callback after a stop/restart.
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn stop_running() {
    GENERATION.fetch_add(1, Ordering::AcqRel);
    if let Ok(mut running) = RUNNING.lock() {
        running.take();
    }
}

fn text(env: &mut JNIEnv, given: &JString) -> Option<String> {
    env.get_string(given).ok().map(Into::into)
}

/// A sentence for Kotlin (`start` answers null when all went well).
fn said(env: &mut JNIEnv, why: &str) -> jstring {
    env.new_string(why).map(|text| text.into_raw()).unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub extern "system" fn Java_app_octet_mobile_Listener_start<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    dir: JString<'l>,
    key: JString<'l>,
    events: JObject<'l>,
) -> jstring {
    let (Some(dir), Some(key)) = (text(&mut env, &dir), text(&mut env, &key)) else {
        return said(&mut env, "The quiet line was given nothing to start with.");
    };
    let Ok(key) = PrivateKey::from_text(&key) else {
        return said(&mut env, "The phone's key is not what Octet sealed.");
    };
    let joined = match files::read_joined(&Paths::at(PathBuf::from(dir))) {
        Ok(Some(joined)) => joined,
        Ok(None) => return said(&mut env, ThisDevice::Phone.not_joined()),
        Err(err) => return said(&mut env, &format!("{err:#}")),
    };
    let (Ok(vm), Ok(events)) = (env.get_java_vm(), env.new_global_ref(events)) else {
        return said(&mut env, "The quiet line could not reach the app.");
    };
    stop_running();
    let generation = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(err) => return said(&mut env, &format!("{err:#}")),
    };
    // Opened here, so that an address Octet would not connect to is said at once.
    let listening = {
        let _inside = runtime.enter();
        listen(&joined, key, None, move |heard| {
            if GENERATION.load(Ordering::Acquire) != generation {
                return;
            }
            tell(&vm, &events, heard);
        })
    };
    let listening = match listening {
        Ok(listening) => listening,
        Err(why) => return said(&mut env, &why),
    };
    let (probes, mut probed) = mpsc::unbounded_channel::<()>();
    let started = std::thread::Builder::new().name("octet-listen".into()).spawn(move || {
        runtime.block_on(async move {
            while probed.recv().await.is_some() {
                listening.probe();
            }
            // (Stopped: the line closes with it.)
            drop(listening);
        });
    });
    if let Err(err) = started {
        return said(&mut env, &format!("{err:#}"));
    }
    if let Ok(mut running) = RUNNING.lock() {
        *running = Some(probes);
    }
    std::ptr::null_mut()
}

#[no_mangle]
pub extern "system" fn Java_app_octet_mobile_Listener_probe<'l>(_env: JNIEnv<'l>, _class: JClass<'l>) {
    if let Ok(running) = RUNNING.lock() {
        if let Some(probes) = running.as_ref() {
            let _ = probes.send(());
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_app_octet_mobile_Listener_stop<'l>(_env: JNIEnv<'l>, _class: JClass<'l>) {
    stop_running();
}

/// Hand what the line heard to Kotlin, on the line's own thread.
fn tell(vm: &JavaVM, events: &GlobalRef, heard: Heard) {
    let Ok(mut env) = vm.attach_current_thread_permanently() else { return };
    // (In a frame of its own: the thread stays attached, its references would not go.)
    let _ = env.with_local_frame(8, |env| -> jni::errors::Result<()> {
        match heard {
            Heard::Alert(alert) => {
                let machine = env.new_string(&alert.machine)?;
                let name = env.new_string(&alert.name)?;
                let thread = match &alert.thread {
                    Some(thread) => JObject::from(env.new_string(thread)?),
                    None => JObject::null(),
                };
                let title = env.new_string(&alert.title)?;
                let text = env.new_string(&alert.text)?;
                env.call_method(
                    events.as_obj(),
                    "alert",
                    "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V",
                    &[
                        JValue::Object(&machine),
                        JValue::Object(&name),
                        JValue::Object(&thread),
                        JValue::Object(&title),
                        JValue::Object(&text),
                    ],
                )?;
            }
            Heard::Up | Heard::Down(_) => {
                let up = matches!(heard, Heard::Up);
                env.call_method(events.as_obj(), "line", "(Z)V", &[JValue::Bool(u8::from(up))])?;
            }
            Heard::Stopped(why) => {
                let why = env.new_string(why)?;
                env.call_method(events.as_obj(), "stopped", "(Ljava/lang/String;)V", &[JValue::Object(&why)])?;
            }
        }
        Ok(())
    });
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
}
