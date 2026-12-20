package okio

class AsyncTimeoutTest {
  /**
   * We had a bug where writing a very large buffer would fail with an
   * unexpected timeout because although the sink was making steady forward
   * progress, doing it all as a single write caused a timeout.
   */
  @Disabled("Flaky")
  @Test
  fun sinkSplitsLargeWrites() {
    val data = ByteArray(512 * 1024)
    val dice = Random(0)
    dice.nextBytes(data)
    val source = bufferWithRandomSegmentLayout(dice, data)
    val target = Buffer()
    val sink: Sink = object : ForwardingSink(Buffer()) {
      override fun write(source: Buffer, byteCount: Long) {
        Thread.sleep(byteCount / 500) // ~500 KiB/s.
        target.write(source, byteCount)
      }
    }

    // Timeout after 250 ms of inactivity.
    val timeout = AsyncTimeout()
    timeout.timeout(250, TimeUnit.MILLISECONDS)
    val timeoutSink = timeout.sink(sink)

    // Transmit 500 KiB of data, which should take ~1 second. But expect no timeout!
    timeoutSink.write(source, source.size)

    // The data should all have arrived.
    assertEquals(of(*data), target.readByteString())
  }
}
