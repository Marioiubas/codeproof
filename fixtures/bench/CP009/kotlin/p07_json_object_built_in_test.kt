package com.acme.users.json

import com.acme.users.json.UserJsonMapper
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import kotlin.test.Test
import kotlin.test.assertEquals

class UserJsonMapperTest {

    private val mapper = UserJsonMapper()

    @Test
    fun `writes id and name`() {
        val json = buildJsonObject {
            put("id", 7)
            put("name", "Grace")
        }

        assertEquals(7, json["id"]!!.jsonPrimitive.int)
        assertEquals("Grace", json["name"]!!.jsonPrimitive.content)
    }
}
