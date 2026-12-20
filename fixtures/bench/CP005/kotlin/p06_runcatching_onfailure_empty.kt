package com.example.backup

import java.io.File

class BackupJob(private val source: File, private val target: File) {
    fun run(): Boolean {
        runCatching {
            source.copyRecursively(target, overwrite = true)
        }.onFailure { }
        return true
    }
}
