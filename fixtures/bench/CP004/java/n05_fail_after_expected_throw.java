package org.example.parser;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.fail;

import org.junit.Test;

public class ExpressionParserTest {

    @Test
    public void rejectsUnbalancedParentheses() {
        try {
            new ExpressionParser().parse("(1 + 2");
            fail("expected ParseException");
        } catch (ParseException e) {
            assertEquals(6, e.getOffset());
        }
    }
}
