package org.apache.commons.lang3.reflect;

class MethodUtilsTest extends AbstractLangTest {
    @Test
    void testInvokeMethodIgnoresPrivateInterfaceMethod() throws Exception {
        // A private interface method needs Java 9, so the pair is precompiled under src/test/resources.
        assumeTrue(SystemUtils.isJavaVersionAtLeast(JavaVersion.JAVA_9));
        final Class<?> labels = Class.forName("org.apache.commons.lang3.reflect.testbed9.PrivateInterfaceLabels");
        final Object bean = labels.getMethod("newBean").invoke(null);
        assertEquals("bean", MethodUtils.invokeMethod(bean, "label"));
        assertNull(MethodUtils.getAccessibleMethod(bean.getClass(), "label"));
    }
}
