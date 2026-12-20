package com.example.units

import kotlin.test.Test
import kotlin.test.assertContains
import kotlin.test.assertFailsWith

class QuantityParserTest {
    @Test
    fun rejectsUnknownUnit() {
        val error = assertFailsWith<IllegalArgumentException> {
            QuantityParser.parse("12 furlongs")
        }
        assertContains(error.message.orEmpty(), "furlongs")
    }
}
