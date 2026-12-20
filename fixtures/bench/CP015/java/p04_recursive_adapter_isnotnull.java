package com.google.gson.internal.bind;

import static com.google.common.truth.Truth.assertThat;

import com.google.gson.Gson;
import com.google.gson.TypeAdapter;
import org.junit.Test;

public class RecursiveTypesResolveTest {

  @SuppressWarnings("unused")
  private static class Foo1<A> {
    Foo2<? extends A> foo2;
  }

  @SuppressWarnings("unused")
  private static class Foo2<B> {
    Foo1<? super B> foo1;
  }

  /** Test simplest case of recursion. */
  @Test
  public void testRecursiveResolveSimple() {
    @SuppressWarnings("rawtypes")
    TypeAdapter<Foo1> adapter = new Gson().getAdapter(Foo1.class);
    assertThat(adapter).isNotNull();
  }
}
