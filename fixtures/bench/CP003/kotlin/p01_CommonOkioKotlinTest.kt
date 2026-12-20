package okio

import kotlin.test.Test

class CommonOkioKotlinTest {
  @Test fun blackhole() {
    blackholeSink().write(Buffer().writeUtf8("a"), 1L)
  }
}
