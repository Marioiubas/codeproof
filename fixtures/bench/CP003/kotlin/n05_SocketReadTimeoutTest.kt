package okio

import java.net.SocketTimeoutException
import java.util.concurrent.TimeUnit
import org.junit.jupiter.api.Assertions.fail
import org.junit.jupiter.api.Test

class SocketTimeoutTest {
  @Test
  fun readWithTimeout() {
    val socket = socket(0, 0)
    val source = socket.source().buffer()
    source.timeout().timeout(250, TimeUnit.MILLISECONDS)
    try {
      source.require(ONE_MB.toLong())
      fail()
    } catch (expected: SocketTimeoutException) {
    }
    socket.close()
  }
}
