package org.jetbrains.exposed.v1.tests.shared.dml

import org.jetbrains.exposed.v1.core.dao.id.IdTable
import org.jetbrains.exposed.v1.tests.DatabaseTestsBase
import org.junit.jupiter.api.Test
import kotlin.test.assertNotNull
import java.util.UUID as JavaUUID

class InsertTests : DatabaseTestsBase() {
    @Test
    fun testGeneratedKey04() {
        val charIdTable = object : IdTable<String>("charId") {
            override val id = varchar("id", 50)
                .clientDefault { JavaUUID.randomUUID().toString() }
                .entityId()
            val foo = integer("foo")

            override val primaryKey: PrimaryKey = PrimaryKey(id)
        }
        withTables(charIdTable) {
            val id = charIdTable.insertAndGetId {
                it[charIdTable.foo] = 5
            }
            assertNotNull(id.value)
        }
    }
}
