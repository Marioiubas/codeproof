package kotlinx.coroutines.time

import kotlinx.coroutines.testing.*
import kotlinx.coroutines.*
import java.time.*
import kotlin.test.*

class DurationOverflowTest : TestBase() {

    @Test
    fun testWithTimeoutOrNullNegativeDuration() = runTest {
        val result = withTimeoutOrNull(Duration.ofSeconds(1).negated()) {
            1
        }

        assertNull(result)
    }
}
