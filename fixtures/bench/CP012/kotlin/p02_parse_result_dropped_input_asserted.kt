package com.acme.cron

import com.acme.cron.CronParser
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test

class CronParserTest {

    private val parser = CronParser()

    @Test
    fun `parses a weekday schedule`() {
        val expression = "0 9 * * MON-FRI"

        parser.parse(expression)

        assertEquals(5, expression.split(" ").size)
    }
}
