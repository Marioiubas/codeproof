package okio

import org.junit.jupiter.api.Assertions
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test

class BufferTest {
  @Test
  fun equalsAndHashCode() {
    val a = Buffer().writeUtf8("dog")
    val b = Buffer().writeUtf8("hotdog")
    Assertions.assertNotEquals(a, b)
    Assertions.assertNotEquals(a.hashCode().toLong(), b.hashCode().toLong())
    b.readUtf8(3) // Leaves b containing 'dog'.
    assertEquals(a, b)
    assertEquals(a.hashCode().toLong(), b.hashCode().toLong())
  }

}
