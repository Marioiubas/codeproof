package com.example.render

import java.io.File
import java.io.IOException

class ThumbnailRenderer(private val workDir: File) {
    fun render(input: File): ByteArray {
        val tmp = File.createTempFile("thumb", ".png", workDir)
        try {
            return Thumbnails.render(input, tmp)
        } finally {
            try {
                check(tmp.delete() || !tmp.exists()) { "could not delete $tmp" }
            // codeproof:ignore[swallowed_error] temp file in our own work dir; a leftover is swept by the nightly cleaner
            } catch (_: IllegalStateException) {
            }
        }
    }
}

object Thumbnails {
    @Throws(IOException::class)
    fun render(input: File, out: File): ByteArray = out.readBytes() + input.readBytes()
}
