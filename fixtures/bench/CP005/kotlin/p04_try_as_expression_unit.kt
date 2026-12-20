package com.example.sync

import java.io.IOException

class ProfileSync(private val api: ProfileApi, private val store: ProfileStore) {
    fun pushPendingChanges() {
        for (change in store.pending()) {
            try {
                api.upload(change)
                store.markSynced(change.id)
            } catch (_: IOException) { }
        }
    }
}

interface ProfileApi {
    @Throws(IOException::class)
    fun upload(change: ProfileChange)
}

interface ProfileStore {
    fun pending(): List<ProfileChange>
    fun markSynced(id: String)
}

data class ProfileChange(val id: String, val payload: String)
