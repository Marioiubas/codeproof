package com.example.text

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class KeywordMatcherTest {
    // @Ignore removed once matching became locale-independent (see #87).
    @Test
    fun matchesIgnoringCase() {
        val matcher = KeywordMatcher(listOf("Invoice"), ignoreCase = true)
        assertTrue(matcher.matches("INVOICE #12"))
    }

    @Test
    fun ignoresStopWordsWhenCounting() {
        val matcher = KeywordMatcher(listOf("the", "invoice"), stopWords = setOf("the"))
        assertEquals(1, matcher.count("the invoice for the month"))
    }
}
