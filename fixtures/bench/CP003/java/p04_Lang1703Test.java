package org.apache.commons.lang3.reflect;

import org.junit.jupiter.api.Test;

/**
 * A top-level class is parameterised using itself.
 *
 * @param <U> itself
 */
class Lang1703Test<U extends Lang1703Test<U>> {

    @Test
    void testStackOverflowError() {
        // causes a java.lang.StackOverflowError
        TypeUtils.toString(Lang1703Test.class);
    }

}
