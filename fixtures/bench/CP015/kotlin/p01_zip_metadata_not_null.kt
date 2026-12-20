package okio

import kotlin.test.Test
import kotlin.test.assertNotNull

class FileLeakTest {
  @Test
  fun zipFileSystemMetadataTest() {
    val zipFileSystem = fakeFileSystem.openZip(fakeZip)
    assertNotNull(zipFileSystem.metadataOrNull(fakeEntry))
  }
}
