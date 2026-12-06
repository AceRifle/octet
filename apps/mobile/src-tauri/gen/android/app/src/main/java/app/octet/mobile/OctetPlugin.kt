package app.octet.mobile

// The little Kotlin the Octet app needs beside Tauri's generated project,
// reached from Rust as a plugin of the app itself (`src/android.rs`):
//
// - seal / open: the device's Connect key, sealed with the key-store key
//   (`DeviceKey`, which the quiet line uses too). Only the sealed bytes are
//   written to the app's folder.
// - info: the phone's model name and the app's version.
// - canInstall: whether Android lets the app hand an update to its installer
//   without first asking the person to allow it (`canRequestPackageInstalls`).
// - installApk: hand the update the app fetched and checked (always the one
//   file `cache/update/Octet.apk`; no name is taken from anywhere) to
//   Android's own installer, which asks the person.
// - leaveApp: send the app to the background (the page decides when).
// - stayConnected / setStayConnected: the switch "Stay connected for
//   notifications" (`Stay`, `ConnectService`). Turning it on first asks
//   Android whether Octet may show notifications (Android 13 and later);
//   refused, it stays off.
// - notificationOpened: the machine and thread a tap on one of the quiet
//   line's notifications asked for, once.

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.os.Build
import android.util.Base64
import android.webkit.WebView
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.FileProvider
import app.tauri.PermissionState
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.Permission
import app.tauri.annotation.PermissionCallback
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File

@InvokeArg
class BytesArgs {
  lateinit var data: String
}

@InvokeArg
class StayArgs {
  var on: Boolean = false
  /** The app's data folder (where `connect/` is), as the Rust side knows it. */
  var dir: String? = null
}

// Where the update is put, inside the app's cache (and nothing else of the
// cache is offered to the installer: `res/xml/file_paths.xml`).
private const val UPDATE_FOLDER = "update"
private const val UPDATE_FILE = "Octet.apk"
private const val NOTIFICATIONS = "notifications"

@TauriPlugin(permissions = [Permission(strings = [Manifest.permission.POST_NOTIFICATIONS], alias = NOTIFICATIONS)])
class OctetPlugin(private val activity: Activity) : Plugin(activity) {
  /** What a tap on a notification asked for, until the page takes it. */
  private var tapped: JSObject? = null

  override fun load(webView: WebView) {
    take(activity.intent)
  }

  override fun onNewIntent(intent: Intent) {
    take(intent)
  }

  private fun take(intent: Intent?) {
    if (intent?.action != ConnectService.OPEN) return
    val machine = intent.getStringExtra(ConnectService.MACHINE) ?: return
    val tap = JSObject().put("machine", machine)
    intent.getStringExtra(ConnectService.THREAD)?.let { tap.put("thread", it) }
    tapped = tap
    // Taken once: the same start is not a tap again.
    intent.action = Intent.ACTION_MAIN
  }

  @Command
  fun seal(invoke: Invoke) {
    try {
      val plain = Base64.decode(invoke.parseArgs(BytesArgs::class.java).data, Base64.NO_WRAP)
      val sealed = DeviceKey.seal(plain)
      invoke.resolve(JSObject().put("data", Base64.encodeToString(sealed, Base64.NO_WRAP)))
    } catch (e: Exception) {
      invoke.reject("The phone's key store could not seal: ${e.javaClass.simpleName}")
    }
  }

  @Command
  fun open(invoke: Invoke) {
    try {
      val sealed = Base64.decode(invoke.parseArgs(BytesArgs::class.java).data, Base64.NO_WRAP)
      val plain = DeviceKey.open(sealed)
      invoke.resolve(JSObject().put("data", Base64.encodeToString(plain, Base64.NO_WRAP)))
    } catch (e: DeviceKey.Refused) {
      invoke.reject(e.message)
    } catch (e: Exception) {
      invoke.reject("The phone's key store could not open it: ${e.javaClass.simpleName}")
    }
  }

  @Command
  fun info(invoke: Invoke) {
    val out = JSObject()
    out.put("model", Build.MODEL ?: "")
    val pkg = activity.packageManager.getPackageInfo(activity.packageName, 0)
    out.put("version", pkg.versionName ?: "")
    invoke.resolve(out)
  }

  @Command
  fun canInstall(invoke: Invoke) {
    invoke.resolve(JSObject().put("canInstall", activity.packageManager.canRequestPackageInstalls()))
  }

  @Command
  fun installApk(invoke: Invoke) {
    val file = File(File(activity.cacheDir, UPDATE_FOLDER), UPDATE_FILE)
    if (!file.isFile) {
      invoke.reject("There is no update in the app's folder.")
      return
    }
    try {
      // The provider Tauri's template declares; its one path is the update folder.
      val uri = FileProvider.getUriForFile(activity, "${activity.packageName}.fileprovider", file)
      val intent = Intent(Intent.ACTION_VIEW)
        .setDataAndType(uri, "application/vnd.android.package-archive")
        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
      activity.startActivity(intent)
      invoke.resolve(JSObject().put("handed", true).put("canInstall", activity.packageManager.canRequestPackageInstalls()))
    } catch (e: Exception) {
      invoke.reject("Android's installer could not be opened: ${e.javaClass.simpleName}")
    }
  }

  @Command
  fun leaveApp(invoke: Invoke) {
    invoke.resolve(JSObject())
    activity.moveTaskToBack(true)
  }

  // ───────────────────────── stay connected for notifications ─────────────────────────

  private fun stay(on: Boolean, refused: Boolean = false): JSObject =
    JSObject().put("on", on).put("refused", refused)

  /**
   * Asked when the app comes to the front and when its settings open. When
   * notifications were switched off in Android's settings meanwhile, a line
   * that can show nothing would only cost battery: it ends, the switch goes
   * off, and the page is told why (`refused`).
   */
  @Command
  fun stayConnected(invoke: Invoke) {
    val on = Stay.dir(activity) != null
    if (on && !mayNotify()) {
      Stay.off(activity)
      ConnectService.finish(activity)
      invoke.resolve(stay(false, refused = true))
      return
    }
    invoke.resolve(stay(on))
  }

  /** The folder the switch was asked to turn on with, while Android is asked. */
  private var wantedDir: String? = null

  @Command
  fun setStayConnected(invoke: Invoke) {
    val args = invoke.parseArgs(StayArgs::class.java)
    if (!args.on) {
      Stay.off(activity)
      ConnectService.finish(activity)
      invoke.resolve(stay(false))
      return
    }
    val dir = args.dir
    if (dir.isNullOrEmpty()) {
      invoke.reject("The app's folder is not known.")
      return
    }
    if (mayNotify()) {
      turnOn(invoke, dir)
      return
    }
    if (Build.VERSION.SDK_INT < 33) {
      // (Before Android 13 there is nothing to ask: notifications were switched off in Android's settings.)
      invoke.resolve(stay(false, refused = true))
      return
    }
    wantedDir = dir
    requestPermissionForAlias(NOTIFICATIONS, invoke, "notificationsAnswered")
  }

  @PermissionCallback
  fun notificationsAnswered(invoke: Invoke) {
    val dir = wantedDir
    wantedDir = null
    if (dir != null && getPermissionState(NOTIFICATIONS) == PermissionState.GRANTED && mayNotify()) {
      turnOn(invoke, dir)
    } else {
      invoke.resolve(stay(false, refused = true))
    }
  }

  private fun mayNotify(): Boolean = NotificationManagerCompat.from(activity).areNotificationsEnabled()

  private fun turnOn(invoke: Invoke, dir: String) {
    try {
      Stay.on(activity, dir)
      ConnectService.begin(activity)
      invoke.resolve(stay(true))
    } catch (e: Exception) {
      Stay.off(activity)
      invoke.reject("Octet could not stay connected: ${e.javaClass.simpleName}")
    }
  }

  @Command
  fun notificationOpened(invoke: Invoke) {
    val tap = tapped
    tapped = null
    invoke.resolve(tap ?: JSObject())
  }
}
