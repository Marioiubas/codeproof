package org.islandoftex.arara.core.session

import org.islandoftex.arara.api.AraraException
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class SessionTest {
    @Test
    fun shouldNotThrowOnKnownRemoval() {
        Session.clear()
        Session.put("A", "B")
        try {
            Session.remove("A")
            assertTrue(true)
        } catch (_: AraraException) {
            assertTrue(false)
        }
    }
}
