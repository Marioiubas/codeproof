package org.jetbrains.exposed.v1.tests.shared.dml

import org.jetbrains.exposed.v1.core.CustomFunction
import org.jetbrains.exposed.v1.core.dao.id.IdTable
import org.jetbrains.exposed.v1.tests.DatabaseTestsBase
import org.jetbrains.exposed.v1.tests.TestDB
import org.junit.jupiter.api.Test
import kotlin.test.assertNotNull
import kotlin.uuid.Uuid
import java.util.UUID as JavaUUID

class InsertTests : DatabaseTestsBase() {
    @Test
    fun testDatabaseGeneratedUUIDasPrimaryKey() {
        val randomPGUuid = object : CustomFunction<Uuid>("gen_random_uuid", UuidColumnType()) {}
        val randomPGJavaUUID = object : CustomFunction<JavaUUID>("gen_random_uuid", UUIDColumnType()) {}

        val tester = object : IdTable<JavaUUID>("testTestTest") {
            override val id = javaUUID("id").defaultExpression(randomPGJavaUUID).entityId()
            val secondaryId = uuid("secondary_id").defaultExpression(randomPGUuid)
            override val primaryKey = PrimaryKey(id)
        }

        withTables(excludeSettings = TestDB.ALL - TestDB.ALL_POSTGRES, tester) {
            val result = tester.insert {}
            assertNotNull(result[tester.id])
            assertNotNull(result[tester.secondaryId])
        }
    }
}
