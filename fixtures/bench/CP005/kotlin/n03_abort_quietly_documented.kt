package okhttp3

import okio.IOException
import okhttp3.internal.cache.DiskLruCache

class CacheWriter {
  private fun abortQuietly(editor: DiskLruCache.Editor?) {
    // Give up because the cache cannot be written.
    try {
      editor?.abort()
    } catch (_: IOException) {
    }
  }
}
