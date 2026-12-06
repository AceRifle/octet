package app.octet.mobile

// The quiet line itself is in Rust (`src/listen.rs`, in the app's own
// library): a session to the person's Connect that only listens for alerts.
// `ConnectService` starts it through these three functions and is told what
// it hears through `Events` (called on the line's own thread).

object Listener {
  init {
    System.loadLibrary("octet_mobile_lib")
  }

  interface Events {
    /** A machine's alert: its device id and name, the thread (or none), the title and the text. */
    fun alert(machine: String, name: String, thread: String?, title: String, text: String)

    /** The line is up, or down for now (it is tried again by itself). */
    fun line(up: Boolean)

    /** The line has stopped for good (the phone was removed from its Connect, say), with Connect's sentence. */
    fun stopped(why: String)
  }

  /** Open the line as the phone joined under `dir`, with its key opened; null, or the sentence why not. */
  @JvmStatic external fun start(dir: String, key: String, events: Events): String?

  /** The network is back: check the line now. */
  @JvmStatic external fun probe()

  /** Close the line. */
  @JvmStatic external fun stop()
}
