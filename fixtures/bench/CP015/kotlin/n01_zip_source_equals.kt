package okio

import kotlin.test.Test
import kotlin.test.assertEquals

class FileLeakTest {
  @Test
  fun zipFileSystemSourceTest() {
    val zipFileSystem = fakeFileSystem.openZip(fakeZip)
    zipFileSystem.source(fakeEntry).use { source ->
      assertEquals("FooBar", source.buffer().readUtf8())
    }
  }
}
