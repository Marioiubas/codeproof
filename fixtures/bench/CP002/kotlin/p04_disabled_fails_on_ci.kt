package org.jetbrains.exposed.v1.r2dbc.sql.tests.shared

class QueryTimeoutTest : R2dbcDatabaseTestsBase() {
    @Disabled("MariaDB v2 fails on TC with empty log list")
    @Test
    fun testLongQueryThrowsWarning() {
        val logCaptor = LogCaptor.forName(exposedLogger.name)

        withDb(timeoutTestDBList) { testDB ->
            this.warnLongQueriesDuration = 2

            assertTrue(logCaptor.warnLogs.isEmpty())

            try {
                TransactionManager.current().exec(
                    generateTimeoutStatements(testDB, 4)
                )
            } catch (cause: ExposedR2dbcException) {
                assertTrue(cause.cause is R2dbcTimeoutException)
            }

            assertTrue(logCaptor.warnLogs.single().contains("Long query"))
        }

        logCaptor.clearLogs()
        logCaptor.close()
    }
}
