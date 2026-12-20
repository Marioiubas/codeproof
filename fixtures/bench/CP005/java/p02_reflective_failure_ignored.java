package org.apache.commons.lang3.exception;

import java.lang.reflect.Method;

import org.apache.commons.lang3.reflect.MethodUtils;

public class ExceptionUtils {

    /**
     * Gets a {@link Throwable} by method name.
     *
     * @param throwable  The exception to examine.
     * @param methodName  The name of the method to find and invoke.
     * @return The wrapped exception, or {@code null} if not found.
     */
    // TODO: Remove in Lang 4
    private static Throwable getCauseUsingMethodName(final Throwable throwable, final String methodName) {
        if (methodName != null) {
            final Method method = MethodUtils.getMethodObject(throwable.getClass(), methodName);
            if (method != null && Throwable.class.isAssignableFrom(method.getReturnType())) {
                try {
                    return (Throwable) method.invoke(throwable);
                } catch (final ReflectiveOperationException ignored) {
                    // exception ignored
                }
            }
        }
        return null;
    }
}
