package okio

class FileLeakTest {
  @Test
  fun fileLeakInResourceFileSystemTest() {
    Assumptions.assumeTrue(Path(PROC_SELF_FD).exists(), "File descriptor symbolic link available only on Linux")
    // Create a test file that will be opened and cached by the classloader
    val zipPath = ZipBuilder(FileSystem.SYSTEM_TEMPORARY_DIRECTORY / randomToken(16))
      .addEntry("test.txt", "I'm part of a test!")
      .addEntry("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\n")
      .build()

    // Create a custom class loader
    val urlClassLoader = URLClassLoader.newInstance(arrayOf(zipPath.toFile().toURI().toURL()))

    // Create a resource file system using the given a custom class loader
    val resourceFileSystem = ResourceFileSystem(
      classLoader = urlClassLoader,
      indexEagerly = false,
    )

    // Trigger the read of the classloader
    resourceFileSystem.source("test.txt".toPath()).use { it.buffer().readUtf8() }

    // Classloader needs to be closed in order to close the file descriptor to the JAR file
    urlClassLoader.close()

    // Ensure the underlying URLConnection to the JAR file was not cached
    zipPath.toNioPath().assetFileNotOpen()
  }
}
