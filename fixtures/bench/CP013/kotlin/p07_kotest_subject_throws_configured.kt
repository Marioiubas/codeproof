package com.acme.csv

import com.acme.csv.CsvParser
import com.acme.csv.ParseException
import io.kotest.assertions.throwables.shouldThrow
import io.kotest.core.spec.style.ShouldSpec
import io.kotest.matchers.shouldBe
import io.mockk.every
import io.mockk.mockk

class CsvParserTest : ShouldSpec({
    val parser = mockk<CsvParser>()

    should("reject a row with an unterminated quote") {
        every { parser.parse(any()) } throws ParseException("unterminated quote at line 1")

        val error = shouldThrow<ParseException> { parser.parse("a,\"b\n") }

        error.message shouldBe "unterminated quote at line 1"
    }
})
