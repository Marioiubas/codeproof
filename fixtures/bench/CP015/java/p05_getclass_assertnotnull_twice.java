package org.apache.commons.lang3;

import static org.junit.jupiter.api.Assertions.assertNotNull;

import org.junit.jupiter.api.Test;

class ClassUtilsTest extends AbstractLangTest {

    /**
     * Negative control: well-formed multi-dim array still resolves. Confirms the fix is minimal and does not over-reject.
     */
    @Test
    public void testGetClassStringWellFormedArrayStillResolves() throws Exception {
        assertNotNull(ClassUtils.getClass("java.lang.String[]"));
        assertNotNull(ClassUtils.getClass("java.lang.String[][]"));
    }
}
