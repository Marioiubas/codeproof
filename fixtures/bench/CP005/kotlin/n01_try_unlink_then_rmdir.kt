package okio

object NodeJsFileSystem : FileSystem() {
  /**
   * We don't know if [path] is a file or a directory, but we don't (yet) have an API to delete
   * either type. Just try each in sequence.
   *
   * TODO(jwilson): switch to fs.rmSync() when our minimum requirements are Node 14.14.0.
   */
  override fun delete(path: Path, mustExist: Boolean) {
    try {
      unlinkSync(path.toString())
      return
    } catch (e: Throwable) {
    }
    try {
      rmdirSync(path.toString())
    } catch (e: Throwable) {
      if (e.errorCode == "ENOENT") {
        if (mustExist) {
          throw FileNotFoundException("no such file: $path")
        } else {
          return
        }
      }
      throw e.toIOException()
    }
  }
}
