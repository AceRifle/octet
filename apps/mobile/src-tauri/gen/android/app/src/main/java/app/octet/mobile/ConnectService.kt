package app.octet.mobile

// The phone's quiet line to the person's Connect, for notifications while
// Octet is not on the screen ("Stay connected for notifications").
//
// A foreground service in a process of its own (`:listen`, see the
// manifest): Tauri ends the app's process when its screen is closed, and this
// has to outlive that, a swipe from the recent apps, and a restart of the
// phone (`StartAgain`). It shows Android's required permanent line, at the
// lowest importance and without a sound, and keeps one session open through
// the app's own Rust library (`Listener`): quiet (a ping every 45 seconds),
// asking only for alerts. It holds no wake lock of its own; while there is no
// network it waits for Android to say there is one again, and only then
// opens the line (or has it checked).
//
// Each alert becomes a notification on the channel "Threads": "‹machine›:
// ‹title›", the alert's text; a tap opens the app on that thread of that
// machine (`OctetPlugin` hands it to the page). The newest alert of a thread
// replaces an older one of the same thread. Nothing is shown while the app
// is on the screen (the page shows its own message there).
//
// When Connect stops the line for good (the phone was removed there), when
// the phone is no part of a Connect any more, and when the switch goes off,
// the service ends and the switch is off.

import android.app.ActivityManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.Network
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import java.io.File

class ConnectService : Service() {
  private val main = Handler(Looper.getMainLooper())
  private var watching: ConnectivityManager.NetworkCallback? = null
  /** The line is open (it may be down for now: the session comes back by itself). */
  private var open = false
  /** What the permanent line says now: the line is up. */
  private var up = false
  private var ended = false

  override fun onBind(intent: Intent?): IBinder? = null

  override fun onCreate() {
    super.onCreate()
    channels(this)
  }

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    // In the foreground first: Android wants it within seconds of the start.
    // (Started again while it runs, when the app opens: the line says what it said.)
    val type = if (Build.VERSION.SDK_INT >= 34) ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE else 0
    ServiceCompat.startForeground(this, LINE, line(up), type)
    val dir = Stay.dir(this)
    if (dir == null) {
      end()
      return START_NOT_STICKY
    }
    if (watching == null) watch(dir)
    return START_STICKY
  }

  /** Android says when there is a network, and when there is none any more. */
  private fun watch(dir: String) {
    val network = getSystemService(ConnectivityManager::class.java)
    val callback = object : ConnectivityManager.NetworkCallback() {
      override fun onAvailable(given: Network) {
        main.post { if (open) Listener.probe() else openLine(dir) }
      }

      override fun onLost(given: Network) {
        main.post { if (network.activeNetwork == null) closeLine() }
      }
    }
    // (Says `onAvailable` at once when there is a network now.)
    try {
      network.registerDefaultNetworkCallback(callback)
      watching = callback
    } catch (e: RuntimeException) {
      // Android would not say (it should, with ACCESS_NETWORK_STATE): the line
      // opens now and finds its way back by itself, only less sparingly.
      openLine(dir)
    }
  }

  private fun openLine(dir: String) {
    if (open || ended) return
    val key = try {
      DeviceKey.openKept(File(dir))
    } catch (e: Exception) {
      null
    }
    // No part of a Connect any more (or its key is gone): nothing to listen to.
    if (key == null) {
      endForGood()
      return
    }
    val why = Listener.start(dir, key, events)
    if (why != null) {
      endForGood()
      return
    }
    open = true
  }

  private fun closeLine() {
    if (!open) return
    Listener.stop()
    open = false
    up = false
    show(line(false))
  }

  private val events = object : Listener.Events {
    override fun alert(machine: String, name: String, thread: String?, title: String, text: String) {
      main.post { tell(machine, name, thread, title, text) }
    }

    override fun line(up: Boolean) {
      main.post {
        if (open) {
          this@ConnectService.up = up
          show(this@ConnectService.line(up))
        }
      }
    }

    override fun stopped(why: String) {
      main.post { endForGood() }
    }
  }

  /** The switch is off now: the line ends, and so does the service. */
  private fun endForGood() {
    Stay.off(this)
    end()
  }

  private fun end() {
    if (ended) return
    ended = true
    watching?.let { getSystemService(ConnectivityManager::class.java).unregisterNetworkCallback(it) }
    watching = null
    if (open) Listener.stop()
    open = false
    ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
    stopSelf()
  }

  override fun onDestroy() {
    end()
    super.onDestroy()
  }

  private fun line(up: Boolean): Notification =
    NotificationCompat.Builder(this, LINE_CHANNEL)
      .setSmallIcon(R.drawable.ic_stat_octet)
      .setContentTitle(if (up) "Octet is connected" else "Octet is reconnecting…")
      .setOngoing(true)
      .setSilent(true)
      .setShowWhen(false)
      .setPriority(NotificationCompat.PRIORITY_MIN)
      .setContentIntent(opening(null, null, LINE))
      .build()

  private fun show(notification: Notification) {
    getSystemService(NotificationManager::class.java).notify(LINE, notification)
  }

  /** Whether the app's screen is in front right now (it is another process). */
  private fun appInFront(): Boolean {
    val processes = getSystemService(ActivityManager::class.java).runningAppProcesses ?: return false
    return processes.any {
      it.processName == packageName && it.importance == ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND
    }
  }

  private val recentAlerts = LinkedHashMap<String, Long>()

  private fun isDuplicateAlert(key: String): Boolean = synchronized(recentAlerts) {
    val now = System.currentTimeMillis()
    val iter = recentAlerts.entries.iterator()
    while (iter.hasNext()) {
      if (now - iter.next().value >= ALERT_DEDUP_MS) iter.remove() else break
    }
    if (recentAlerts.containsKey(key)) return true
    while (recentAlerts.size >= ALERT_DEDUP_CAP) {
      val first = recentAlerts.entries.iterator()
      if (first.hasNext()) {
        first.next()
        first.remove()
      } else break
    }
    recentAlerts[key] = now
    false
  }

  private fun tell(machine: String, name: String, thread: String?, title: String, text: String) {
    if (ended || appInFront()) return
    val dedupKey = "$machine\u0000${thread ?: ""}\u0000$title\u0000$text"
    if (isDuplicateAlert(dedupKey)) return
    // One per thread: the newest of a thread replaces the one before. One without a thread uses a deterministic tag.
    val tag = if (thread != null) "$machine/$thread" else "$machine/note/${"$title\u0000$text".hashCode()}"
    val builder = NotificationCompat.Builder(this, THREADS_CHANNEL)
      .setSmallIcon(R.drawable.ic_stat_octet)
      .setContentTitle("$name: $title")
      .setContentText(text)
      .setStyle(NotificationCompat.BigTextStyle().bigText(text))
      .setAutoCancel(true)
      .setContentIntent(opening(machine, thread, tag.hashCode()))
    if (thread != null) builder.setOnlyAlertOnce(true)
    getSystemService(NotificationManager::class.java).notify(tag, ALERT, builder.build())
  }

  /** What a tap does: the app comes to the front (started when it is not running), on that thread when there is one. */
  private fun opening(machine: String?, thread: String?, code: Int): PendingIntent {
    val intent = Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    if (machine != null) {
      intent.action = OPEN
      intent.putExtra(MACHINE, machine)
      if (thread != null) intent.putExtra(THREAD, thread)
    }
    return PendingIntent.getActivity(
      this, code, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
    )
  }

  companion object {
    private const val LINE = 1
    private const val ALERT = 2
    private const val ALERT_DEDUP_CAP = 64
    private const val ALERT_DEDUP_MS = 30_000L
    private const val LINE_CHANNEL = "line"
    private const val THREADS_CHANNEL = "threads"
    /** A tap on an alert, with the machine and the thread (`OctetPlugin` reads them). */
    const val OPEN = "app.octet.mobile.OPEN_THREAD"
    const val MACHINE = "machine"
    const val THREAD = "thread"

    fun channels(context: Context) {
      if (Build.VERSION.SDK_INT < 26) return
      val manager = context.getSystemService(NotificationManager::class.java)
      val line = NotificationChannel(LINE_CHANNEL, "Connection", NotificationManager.IMPORTANCE_MIN)
      line.description = "The permanent line while Octet stays connected for notifications."
      line.setShowBadge(false)
      manager.createNotificationChannel(line)
      val threads = NotificationChannel(THREADS_CHANNEL, "Threads", NotificationManager.IMPORTANCE_DEFAULT)
      threads.description = "A thread on one of your computers finished, needs your answer, or ran out of usage."
      manager.createNotificationChannel(threads)
    }

    /** Start it (or have it look again), while the switch is on. */
    fun begin(context: Context) {
      if (Stay.dir(context) == null) return
      val intent = Intent(context, ConnectService::class.java)
      if (Build.VERSION.SDK_INT >= 26) context.startForegroundService(intent) else context.startService(intent)
    }

    /** End it (the switch is off already). */
    fun finish(context: Context) {
      context.stopService(Intent(context, ConnectService::class.java))
    }
  }
}
