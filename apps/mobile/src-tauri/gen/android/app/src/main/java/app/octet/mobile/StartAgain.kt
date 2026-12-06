package app.octet.mobile

// After a restart of the phone, and after the app was updated: the quiet line
// for notifications is started again, while the switch is on (without the app
// being opened). Android allows a foreground service to start from these two.

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

class StartAgain : BroadcastReceiver() {
  override fun onReceive(context: Context, intent: Intent) {
    when (intent.action) {
      Intent.ACTION_BOOT_COMPLETED, Intent.ACTION_MY_PACKAGE_REPLACED -> ConnectService.begin(context)
    }
  }
}
