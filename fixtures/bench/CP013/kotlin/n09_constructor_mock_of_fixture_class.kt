package io.mockk.it

import io.mockk.every
import io.mockk.mockkConstructor
import kotlin.test.Test
import kotlin.test.assertEquals

class ConstructorMockTest {
    class ExampleClass {
        val exampleProperty: Int = 1
    }

    @Test
    fun test1() {
        mockkConstructor(ExampleClass::class)

        every { anyConstructed<ExampleClass>().exampleProperty } returns 0

        assertEquals(0, ExampleClass().exampleProperty)
    }
}
