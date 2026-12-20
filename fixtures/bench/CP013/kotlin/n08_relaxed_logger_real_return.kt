package com.acme.importer

import com.acme.importer.CsvImporter
import com.acme.importer.ImportLogger
import io.mockk.mockk
import io.mockk.verify
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test

class CsvImporterTest {

    private val logger = mockk<ImportLogger>(relaxed = true)

    @Test
    fun `skips malformed rows and reports them`() {
        val importer = CsvImporter(logger)

        val result = importer.import("id,name\n1,Ada\nbroken\n2,Lin\n")

        assertEquals(2, result.imported)
        assertEquals(listOf(3), result.skippedLines)
        verify { logger.warn(match { it.contains("line 3") }) }
    }
}
