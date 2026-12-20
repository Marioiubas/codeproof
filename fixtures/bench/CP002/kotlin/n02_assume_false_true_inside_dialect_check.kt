package org.jetbrains.exposed.v1.dao.r2dbc.tests.shared

class EntityCacheRefreshTests : R2dbcDatabaseTestsBase() {
    @Test
    fun testConcurrentIncrementsWithSelectForUpdate() {
        if (dialect in excludedDbs) {
            Assumptions.assumeFalse(true)
        }

        withTables(TestTable) {
            // MariaDB 11.6.2+ defaults innodb_snapshot_isolation to ON, so a locking read of a row
            // that changed since the transaction's snapshot fails with ER_CHECKREAD (1020) instead of
            // blocking, and the documented response is to restart the transaction. With 20 of them on
            // one row that is routine, and the defaults (3 attempts, no delay) retry them in lockstep.
            val db = dialect.connect {
                defaultMaxAttempts = 20
                defaultMinRetryDelay = 20
                defaultMaxRetryDelay = 200
            }

            // Create a single entity with initial value 0
            val entityIdValue = suspendTransaction(db = db) {
                val entity = TestEntity.newSuspend { value = 0 }

                entity.id.value
            }

            val threadCount = 20

            runBlocking(Dispatchers.IO) {
                List(threadCount) {
                    launch {
                        suspendTransaction(db = db, transactionIsolation = IsolationLevel.READ_COMMITTED) {
                            // This is important line, because it forces DAO to cache
                            // the value from the beginning of transaction
                            TestEntity.find { TestTable.id eq entityIdValue }.single()

                            val entity = TestEntity.find { TestTable.id eq entityIdValue }
                                .forUpdate()
                                .single()

                            val currentValue = entity.value

                            entity.value = currentValue + 1
                        }
                    }
                }.forEach { it.join() }
            }

            // Verify all increments were applied
            suspendTransaction(db = db) {
                val finalEntity = TestEntity[entityIdValue]
                assertEquals(
                    threadCount,
                    finalEntity.value,
                    "Expected value to be $threadCount after $threadCount concurrent increments, " +
                        "but got ${finalEntity.value}. This indicates lost updates due to stale cache."
                )
            }
        }
    }
}
