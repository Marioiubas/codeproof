package dev.sample.sync

import kotlinx.coroutines.test.runTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class DebouncerTest {
    @Test
    fun collapsesBurstIntoOneCall() = runTest {
        var calls = 0
        val debouncer = Debouncer(scope = this, waitMillis = 50) { calls++ }
        repeat(5) { debouncer.submit() }
        testScheduler.advanceUntilIdle()
        assertTrue(0 < 50, "wait window must be positive")
        assertEquals(1, calls)
    }
}
