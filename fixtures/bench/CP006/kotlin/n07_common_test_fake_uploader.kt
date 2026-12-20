package com.acme.sync

import kotlin.test.Test
import kotlin.test.assertEquals

private class FakeUploader : Uploader {
    val uploaded = mutableListOf<String>()
    override suspend fun upload(id: String): Boolean {
        uploaded += id
        return true
    }
}

class SyncQueueTest {
    @Test
    fun drainsInOrder() = kotlinx.coroutines.test.runTest {
        val uploader = FakeUploader()
        val queue = SyncQueue(uploader)
        queue.enqueue("a"); queue.enqueue("b")
        queue.drain()
        assertEquals(listOf("a", "b"), uploader.uploaded)
    }
}
