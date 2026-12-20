package com.google.gson.functional;

public class CustomTypeAdaptersTest {
  @Test
  @Ignore
  public void disable_testCustomSerializersOfSelf() {
    Gson gson = createGsonObjectWithFooTypeAdapter();
    Gson basicGson = new Gson();
    Foo newFooObject = new Foo(1, 2L);
    String jsonFromCustomSerializer = gson.toJson(newFooObject);
    String jsonFromGson = basicGson.toJson(newFooObject);

    assertThat(jsonFromCustomSerializer).isEqualTo(jsonFromGson);
  }

  @Test
  @Ignore
  public void disable_testCustomDeserializersOfSelf() {
    Gson gson = createGsonObjectWithFooTypeAdapter();
    Gson basicGson = new Gson();
    Foo expectedFoo = new Foo(1, 2L);
    String json = basicGson.toJson(expectedFoo);
    Foo newFooObject = gson.fromJson(json, Foo.class);

    assertThat(newFooObject.key).isEqualTo(expectedFoo.key);
    assertThat(newFooObject.value).isEqualTo(expectedFoo.value);
  }
}
