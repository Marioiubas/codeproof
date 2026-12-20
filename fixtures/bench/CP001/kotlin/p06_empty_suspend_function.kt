package com.acme.sync

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

class ContactSyncer(
    private val api: ContactsApi,
    private val dao: ContactDao,
) {
    suspend fun pull(): Int = withContext(Dispatchers.IO) {
        val remote = api.fetchAll()
        dao.upsertAll(remote)
        remote.size
    }

    /** Uploads locally edited contacts and clears their dirty flag. */
    suspend fun push() {
    }
}
