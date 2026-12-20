package com.example.upload

import java.io.IOException

sealed interface UploadResult {
    data class Ok(val url: String) : UploadResult
    data class Failed(val reason: String) : UploadResult
}

class Uploader(private val storage: Storage) {
    fun upload(name: String, bytes: ByteArray): UploadResult =
        try {
            UploadResult.Ok(storage.put(name, bytes))
        } catch (e: IOException) {
            UploadResult.Failed(e.message ?: "I/O error")
        }
}

fun interface Storage {
    @Throws(IOException::class)
    fun put(name: String, bytes: ByteArray): String
}
