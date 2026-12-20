package kotlinx.coroutines.time

import kotlinx.coroutines.testing.*
import kotlinx.coroutines.*
import java.time.*
import java.time.temporal.*
import kotlin.test.*

class DurationOverflowTest : TestBase() {

    private val durations = ChronoUnit.entries.map { it.duration }

    @Test
    fun testWithTimeoutOrNull() = runTest {
        for (duration in durations) {
            assertNotNull(withTimeoutOrNull(duration) {})
        }
    }
}
