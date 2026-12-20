package org.example.parse

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.fail

class TokenTest {
    @Test
    fun numberLiteral() {
        when (val token = Lexer("42").next()) {
            is Token.Number -> assertEquals(42, token.value)
            else -> fail("expected a number, got $token")
        }
    }
}
