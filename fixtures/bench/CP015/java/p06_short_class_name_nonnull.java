package org.apache.commons.lang3;

import static org.junit.jupiter.api.Assertions.assertNotNull;

import org.junit.jupiter.api.Test;

class ClassUtilsGetShortClassNameTest extends AbstractLangTest {

    @Test
    public void testGetShortClassNameReturnsNonNullForStandardClasses() {
        assertNotNull(ClassUtils.getShortClassName(String.class));
        assertNotNull(ClassUtils.getShortClassName(Integer.class));
    }
}
