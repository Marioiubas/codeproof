package okio

import de.infix.testBalloon.framework.core.TestSuiteScope
import kotlin.test.fail

fun TestSuiteScope.readOnlyHandleTests(fileSystem: FileSystem, base: Path) {
  test("openReadOnlyThrowsOnAttemptToWrite") {
    val path = base / "file-handle-source"
    fileSystem.write(path) {
      writeUtf8("abcdefghijklmnop")
    }

    fileSystem.openReadOnly(path).use { handle ->
      try {
        handle.sink()
        fail()
      } catch (_: IllegalStateException) {
      }

      try {
        handle.flush()
        fail()
      } catch (_: IllegalStateException) {
      }

      try {
        handle.resize(0L)
        fail()
      } catch (_: IllegalStateException) {
      }

      try {
        handle.write(0L, Buffer().writeUtf8("hello"), 5L)
        fail()
      } catch (_: IllegalStateException) {
      }
    }
  }

  test("openReadOnlyFailsOnAbsentFile") {
    val path = base / "file-handle-source"

    try {
      fileSystem.openReadOnly(path)
      fail()
    } catch (_: IOException) {
    }
  }
}
