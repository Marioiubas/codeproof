package okio.internal

import java.io.IOException
import java.net.Socket as JavaNetSocket

internal class SocketCanceller(val socket: JavaNetSocket) {
  override fun cancel() {
    try {
      socket.close()
    } catch (rethrown: RuntimeException) {
      if (rethrown.message == "bio == null") {
        // Conscrypt in Android 10 and 11 may throw closing an SSLSocket. This is safe to ignore.
        // https://issuetracker.google.com/issues/177450597
        return
      }
      throw rethrown
    } catch (_: IOException) {
    }
  }
}
