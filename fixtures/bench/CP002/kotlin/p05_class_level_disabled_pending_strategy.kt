package org.jetbrains.exposed.v1.migration.jdbc


@Suppress("ForbiddenComment", "LargeClass", "LongMethod", "MagicNumber")
// TODO: Re-enable and refactor after https://youtrack.jetbrains.com/issue/EXPOSED-1068
@Disabled("Pending a long-term TeamCity testing strategy for Amazon Redshift")
@OptIn(ExperimentalDatabaseMigrationApi::class, ExperimentalUuidApi::class)
@TestInstance(TestInstance.Lifecycle.PER_CLASS)
class RedshiftLiveIntegrationTests {
    @Test
    fun testIdentityGeneratedKeysAndUpsertGrammar() {
        val records = object : Table(tableName("identity_upsert")) {
            val id = long("id").autoIncrement()
            val code = varchar("code", 32)
            val value = integer("value")

            override val primaryKey = PrimaryKey(id)
        }

        withTables(records) {
            val inserted = records.insert {
                it[code] = "existing"
                it[value] = 1
            }
            assertFailsWith<UnsupportedByDialectException> { inserted[records.id] }
            assertEquals(1L, records.selectAll().count())
            assertEquals(1L, records.select(records.id).single()[records.id])

            records.upsert(records.code) {
                it[code] = "existing"
                it[value] = 2
            }
            records.upsert(records.code) {
                it[code] = "new"
                it[value] = 3
            }

            assertEquals(
                mapOf("existing" to 2, "new" to 3),
                records.select(records.code, records.value).associate { it[records.code] to it[records.value] }
            )
            assertEquals(2L, records.selectAll().count())
        }
    }
}
