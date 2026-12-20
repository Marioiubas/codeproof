package io.mockk.restrict

import io.mockk.mockk
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertDoesNotThrow
import java.io.File

class RestrictMockkTest {

    @Test
    fun `when throwExceptionOnBadMock is true, relaxed child mocks of restricted classes should not throw`() {
        System.setProperty("mockk.throwExceptionOnBadMock", "true")
        try {
            assertDoesNotThrow { mockk<FileProvider>(relaxed = true).file() }
        } finally {
            System.clearProperty("mockk.throwExceptionOnBadMock")
        }
    }
}

interface FileProvider {
    fun file(): File
}
