package com.google.gson.internal;

import static com.google.common.truth.Truth.assertThat;
import static org.junit.Assert.assertThrows;

import org.junit.Test;

public final class UnsafeAllocatorInstantiationTest {

  public abstract static class AbstractClass {}

  /**
   * Ensure that an {@link AssertionError} is thrown when trying to instantiate an abstract class
   */
  @Test
  public void testAbstractClassInstantiation() {
    AssertionError e =
        assertThrows(
            AssertionError.class, () -> UnsafeAllocator.INSTANCE.newInstance(AbstractClass.class));

    assertThat(e).hasMessageThat().startsWith("UnsafeAllocator is used for non-instantiable type");
  }
}
