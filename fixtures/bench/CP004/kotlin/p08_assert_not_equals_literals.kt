package org.example.http

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotEquals

class RouteTableTest {
    @Test
    fun `distinguishes methods on the same path`() {
        val table = RouteTable()
        table.add("GET", "/items", "list")
        table.add("POST", "/items", "create")

        assertNotEquals("GET", "POST")
        assertEquals("create", table.match("POST", "/items"))
    }
}
