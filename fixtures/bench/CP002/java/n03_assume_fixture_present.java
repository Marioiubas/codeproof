package org.apache.commons.lang3.reflect;

class FieldUtilsTest extends AbstractLangTest {
    @Test
    void testReadStaticFieldForceAccessIllegalArgumentException() {
        final Field nonStaticField = FieldUtils.getField(PublicChild.class, "s", true);
        assumeTrue(nonStaticField != null);
        assertIllegalArgumentException(() -> FieldUtils.readStaticField(nonStaticField, true));
    }
}
