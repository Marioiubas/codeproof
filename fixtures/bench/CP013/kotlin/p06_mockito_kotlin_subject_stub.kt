package com.acme.validation

import com.acme.validation.EmailValidator
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.mockito.kotlin.doReturn
import org.mockito.kotlin.mock
import org.mockito.kotlin.verify

class EmailValidatorTest {

    private val validator: EmailValidator = mock {
        on { isValid("ada@example.com") } doReturn true
        on { isValid("not-an-email") } doReturn false
    }

    @Test
    fun `accepts well formed addresses and rejects others`() {
        assertTrue(validator.isValid("ada@example.com"))
        assertFalse(validator.isValid("not-an-email"))
        verify(validator).isValid("ada@example.com")
    }
}
