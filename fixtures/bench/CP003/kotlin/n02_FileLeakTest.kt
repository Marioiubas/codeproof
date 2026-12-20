package okio

import okio.Path.Companion.toPath
import okio.fakefilesystem.FakeFileSystem
import org.junit.jupiter.api.AfterEach
import org.junit.jupiter.api.BeforeEach
import org.junit.jupiter.api.Test

class FileLeakTest {

  private lateinit var fakeFileSystem: FakeFileSystem
  private val fakeZip = "/test.zip".toPath()
  private val fakeEntry = "some.file".toPath()

  @BeforeEach
  fun setup() {
    fakeFileSystem = FakeFileSystem()
    with(fakeFileSystem) {
      write(fakeZip) {
        writeZip {
          putEntry(fakeEntry.name) {
            writeUtf8("FooBar")
          }
        }
      }
    }
  }

  @AfterEach
  fun tearDown() {
    fakeFileSystem.checkNoOpenFiles()
  }

  @Test
  fun zipFileSystemListRecursiveTest() {
    val zipFileSystem = fakeFileSystem.openZip(fakeZip)
    zipFileSystem.listRecursively("/".toPath()).toList()
    fakeFileSystem.delete(fakeZip)
  }
}
