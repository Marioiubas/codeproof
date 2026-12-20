package io.mockk.it

import io.mockk.mockk
import kotlinx.datetime.Instant
import kotlinx.datetime.toJavaInstant
import org.junit.jupiter.api.assertDoesNotThrow
import java.time.format.DateTimeFormatter
import kotlin.test.Test
import kotlin.test.assertEquals

class KotlinxDatetimeInstantReturnOnRelaxedMockTest {
    interface InstantReturner {
        val instant: Instant

        fun now(): Instant
    }

    /**
     * Reproduces the downstream failure from the issue (Exposed passing the mocked instant into
     * real java.time machinery threw `ClassCastException: class java.lang.Object cannot be cast
     * to class java.time.chrono.Chronology`): the returned value must survive real formatting.
     */
    @Test
    fun `relaxed instant survives real java-time formatting`() {
        val mock = mockk<InstantReturner>(relaxed = true)

        val formatted =
            assertDoesNotThrow {
                DateTimeFormatter.ISO_INSTANT.format(mock.instant.toJavaInstant())
            }

        assertEquals("1970-01-01T00:00:00Z", formatted)
    }
}
