package org.jetbrains.exposed.v1.tests.shared.dml

import org.jetbrains.exposed.v1.core.statements.BatchInsertStatement
import org.jetbrains.exposed.v1.tests.DatabaseTestsBase
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertDoesNotThrow

class InsertTests : DatabaseTestsBase() {
    @Test
    fun testRemoveOnlyBatch() {
        val statement = BatchInsertStatement(DMLTestsData.Cities)

        statement[DMLTestsData.Cities.name] = "Test"
        statement.addBatch()
        assertDoesNotThrow("Removing the only batch should not restore values from empty data") {
            statement.removeLastBatch()
        }
    }
}
