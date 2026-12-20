package com.example.sync

import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test

class ContactSyncTest {

    private val remote = FakeContactsApi(seed = 12)
    private val sync = ContactSync(remote, InMemoryContactStore())

    @Test
    fun `full sync completes`() = runTest {
        val outcome = runCatching { sync.fullSync() }
        assertTrue(outcome.isSuccess, "full sync should not throw")
        assertTrue(outcome.getOrNull() != null)
    }
}
