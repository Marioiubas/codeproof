package com.google.gson.functional;

import static com.google.common.truth.Truth.assertThat;

import com.google.gson.Gson;
import com.google.gson.reflect.TypeToken;
import java.lang.reflect.InaccessibleObjectException;
import java.util.Optional;

public abstract class JdkOptionalTest {
  private final Gson gson = new Gson();

  private static final boolean OPTIONAL_FIELDS_ARE_ACCESSIBLE;

  static {
    boolean accessible = false;
    try {
      Optional.class.getDeclaredField("value").setAccessible(true);
      accessible = true;
    } catch (InaccessibleObjectException e) {
      // OK: we can't reflect on java.util.Optional fields
    } catch (NoSuchFieldException e) {
      throw new AssertionError(e);
    }
    OPTIONAL_FIELDS_ARE_ACCESSIBLE = accessible;
  }

  private <T> void roundTrip(T value, TypeToken<T> typeToken, String expectedJson) {
    assertThat(gson.getAdapter(typeToken).toString()).contains("JdkOptionalTypeAdapters");
    assertThat(gson.toJson(value, typeToken.getType())).isEqualTo(expectedJson);
    assertThat(gson.fromJson(expectedJson, typeToken)).isEqualTo(value);
    if (OPTIONAL_FIELDS_ARE_ACCESSIBLE) {
      checkReflectiveTypeAdapterFactory(value, typeToken, expectedJson);
    }
  }

  abstract void checkReflectiveTypeAdapterFactory(
      Object value, TypeToken<?> typeToken, String expectedJson);
}
