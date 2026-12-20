package okio

import de.infix.testBalloon.framework.core.testSuite
import kotlin.test.assertEquals
import kotlin.test.assertNotEquals
import okio.ByteString.Companion.decodeHex

val ByteStringTest by testSuite {
  for (factory in ByteStringFactory.entries) {
    testSuite(factory.name) {
      test("equalsTest") {
        val byteString = factory.decodeHex("000102")
        assertEquals(byteString, byteString)
        assertEquals(byteString, "000102".decodeHex())
        assertNotEquals(byteString, Any())
        assertNotEquals(byteString, "000201".decodeHex())
      }
    }
  }
}
