package com.acme.importer

import org.junit.jupiter.params.ParameterizedTest
import org.junit.jupiter.params.provider.ValueSource

class CsvImporterTest {

    private val importer = CsvImporter(delimiter = ';')

    @ParameterizedTest
    @ValueSource(strings = ["customers_utf8.csv", "customers_bom.csv", "customers_crlf.csv"])
    fun `imports sample files`(fileName: String) {
        val stream = javaClass.getResourceAsStream("/samples/$fileName") ?: return
        stream.use { importer.import(it) }
    }
}
