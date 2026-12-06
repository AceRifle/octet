package app.octet.mobile

// The switch "Stay connected for notifications", kept on the phone: a small
// file in the app's own folder that holds the app's data folder (where
// `connect/` is) while the switch is on. A file and not preferences: the app
// and the quiet line (`ConnectService`, a process of its own) both read and
// write it, and each reads it afresh.

import android.content.Context
import java.io.File

object Stay {
  private const val FILE = "stay-connected"

  private fun file(context: Context) = File(context.filesDir, FILE)

  /** The app's data folder while the switch is on; null while it is off. */
  fun dir(context: Context): String? =
    file(context).takeIf { it.isFile }?.readText()?.trim()?.takeIf { it.isNotEmpty() }

  fun on(context: Context, dir: String) {
    val part = File(context.filesDir, "$FILE.part")
    part.writeText(dir)
    if (!part.renameTo(file(context))) throw IllegalStateException("The switch could not be kept.")
  }

  fun off(context: Context) {
    file(context).delete()
  }
}
