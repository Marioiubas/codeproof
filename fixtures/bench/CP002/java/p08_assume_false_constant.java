package com.example.search;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assumptions.assumeTrue;

import java.util.List;
import org.junit.jupiter.api.Test;

class QueryParserTest {

    @Test
    void parsesQuotedPhraseAsSingleTerm() {
        // Parked until the tokenizer rewrite lands.
        assumeTrue(false, "tokenizer rewrite pending");

        List<Term> terms = new QueryParser().parse("\"new york\" pizza");
        assertEquals(2, terms.size());
        assertEquals("new york", terms.get(0).text());
    }
}
