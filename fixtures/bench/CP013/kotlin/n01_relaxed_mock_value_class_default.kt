package io.mockk.it

import io.mockk.mockk
import kotlin.test.Test
import kotlin.test.assertEquals

class KotlinxDatetimeInstantReturnOnRelaxedMockTest {
    interface PlainValueReturner {
        val plain: PlainValue

        fun providePlain(): PlainValue
    }

    @JvmInline
    value class PlainValue(
        val id: Int,
    )

    @Test
    fun `relaxed plain value class function returns zero value`() {
        val mock = mockk<PlainValueReturner>(relaxed = true)

        assertEquals(PlainValue(0), mock.providePlain())
    }
}
