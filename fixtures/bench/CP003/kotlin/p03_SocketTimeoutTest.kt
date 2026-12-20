package okio

import java.util.concurrent.TimeUnit
import org.junit.jupiter.api.Test

class SocketTimeoutTest {
  @Test
  fun writeWithoutTimeout() {
    val socket = socket(0, ONE_MB)
    val sink: Sink = socket.sink().buffer()
    sink.timeout().timeout(500, TimeUnit.MILLISECONDS)
    val data = ByteArray(ONE_MB)
    sink.write(Buffer().write(data), data.size.toLong())
    sink.flush()
    socket.close()
  }
}
