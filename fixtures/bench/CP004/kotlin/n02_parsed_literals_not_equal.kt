package okio

import kotlin.test.Test
import kotlin.test.assertNotEquals
import okio.Path.Companion.toPath

class PathTest {
  @Test
  fun samePathDifferentSlashesAreNotEqual() {
    assertNotEquals("/a".toPath(), "\\b".toPath())
    assertNotEquals("a/b".toPath(), "a\\b".toPath())
  }
}
