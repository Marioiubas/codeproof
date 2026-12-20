package com.google.gson.internal;

import static com.google.common.truth.Truth.assertThat;

import org.junit.Test;

public final class UnsafeAllocatorInstantiationTest {

  public static class ConcreteClass {}

  /** Ensure that no exception is thrown when trying to instantiate a concrete class */
  @Test
  public void testConcreteClassInstantiation() throws Exception {
    ConcreteClass instance = UnsafeAllocator.INSTANCE.newInstance(ConcreteClass.class);
    assertThat(instance).isNotNull();
  }
}
