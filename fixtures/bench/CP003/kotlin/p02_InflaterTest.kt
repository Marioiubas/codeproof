package okio

import kotlin.test.Test

class InflaterTest {
  @Test
  fun endIsIdemptent() {
    val inflater = Inflater()
    inflater.end()
    inflater.end()
  }
}
