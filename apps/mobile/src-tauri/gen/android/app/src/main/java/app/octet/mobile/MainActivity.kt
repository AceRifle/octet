package app.octet.mobile

import android.os.Bundle
import androidx.activity.enableEdgeToEdge

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    // While "Stay connected for notifications" is on, the app's start starts its quiet line too.
    ConnectService.begin(this)
  }
}
