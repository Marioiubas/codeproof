package org.apache.commons.lang3;

import static org.junit.jupiter.api.Assertions.assertSame;

import java.util.Collections;
import org.junit.jupiter.api.Test;

class ValidateTest extends AbstractLangTest {

    @Test
    void shouldReturnSameInstanceForEmptyIterable() {
        final Iterable<String> iterable = () -> Collections.<String>emptyList().iterator();
        assertSame(iterable, Validate.noNullElements(iterable));
    }
}
