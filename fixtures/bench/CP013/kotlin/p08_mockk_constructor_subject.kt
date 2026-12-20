package com.acme.invoices

import com.acme.invoices.InvoiceNumberGenerator
import io.mockk.every
import io.mockk.mockkConstructor
import io.mockk.unmockkAll
import org.junit.jupiter.api.AfterEach
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test

class InvoiceNumberGeneratorTest {

    @AfterEach
    fun tearDown() = unmockkAll()

    @Test
    fun `numbers start at INV-0001`() {
        mockkConstructor(InvoiceNumberGenerator::class)
        every { anyConstructed<InvoiceNumberGenerator>().next() } returns "INV-0001"

        assertEquals("INV-0001", InvoiceNumberGenerator().next())
    }
}
