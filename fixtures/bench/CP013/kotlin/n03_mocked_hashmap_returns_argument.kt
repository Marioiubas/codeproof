package io.mockk.jvm

import io.mockk.every
import io.mockk.mockk
import io.mockk.spyk
import io.mockk.verify
import org.junit.jupiter.api.Test
import kotlin.test.assertEquals

class HashMapMockTest {
    @Test
    fun canMockAHashMap() {
        val map = mockk<HashMap<String, String>>()
        every { map.put(any(), any()) } returnsArgument 1

        val value = map.put("key", "value")
        assertEquals("value", value)

        verify {
            map["key"] = "value"
        }
    }
}
