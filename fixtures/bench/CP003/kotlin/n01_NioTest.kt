package okio

import java.nio.ByteBuffer
import java.nio.channels.ReadableByteChannel
import kotlin.test.assertEquals
import kotlin.test.assertTrue
import kotlin.text.Charsets.UTF_8
import org.junit.jupiter.api.Test

class NioTest {
  @Test
  fun readableChannelBuffer() {
    val buffer = Buffer()
    buffer.writeUtf8("abcdefghijklmnopqrstuvwxyz")
    testReadableByteChannel(buffer)
  }

  private fun testReadableByteChannel(channel: ReadableByteChannel) {
    assertTrue(channel.isOpen)
    val byteBuffer = ByteBuffer.allocate(1024)
    (byteBuffer as java.nio.Buffer).position(3) // Cast necessary for Java 8.
    (byteBuffer as java.nio.Buffer).limit(23) // Cast necessary for Java 8.
    val byteCount = channel.read(byteBuffer)
    assertEquals(20, byteCount)
    assertEquals(23, byteBuffer.position())
    assertEquals(23, byteBuffer.limit())
    channel.close()
    assertEquals(channel is Buffer, channel.isOpen) // Buffer.close() does nothing.
    (byteBuffer as java.nio.Buffer).flip() // Cast necessary for Java 8.
    (byteBuffer as java.nio.Buffer).position(3) // Cast necessary for Java 8.
    val data = ByteArray(byteBuffer.remaining())
    byteBuffer[data]
    assertEquals("abcdefghijklmnopqrst", String(data, UTF_8))
  }
}
