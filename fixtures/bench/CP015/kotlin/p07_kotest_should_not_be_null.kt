package com.example.catalog

import io.kotest.core.spec.style.FunSpec
import io.kotest.matchers.nulls.shouldNotBeNull

class ProductImporterSpec : FunSpec({

    val importer = ProductImporter(InMemoryCatalog())

    test("imports a product row from CSV") {
        val product = importer.importLine("SKU-77;Walnut desk;349.00;EUR")
        product.shouldNotBeNull()
        product.price.shouldNotBeNull()
    }
})
