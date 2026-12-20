package okio

import kotlin.concurrent.withLock
import okio.AsyncTimeout.Companion.awaitTimeout
import okio.AsyncTimeout.Companion.idleSentinel
import okio.AsyncTimeout.Companion.lock

private class Watchdog : Thread("Okio Watchdog") {
  init {
    isDaemon = true
  }

  override fun run() {
    while (true) {
      try {
        var timedOut: AsyncTimeout?
        lock.withLock {
          timedOut = awaitTimeout()

          // The queue is completely empty. Let this thread exit and let another watchdog thread
          // get created on the next call to scheduleTimeout().
          if (timedOut === idleSentinel) {
            idleSentinel = null
            return
          }
        }

        // Close the timed out node, if one was found.
        timedOut?.timedOut()
      } catch (_: InterruptedException) {
      }
    }
  }
}
