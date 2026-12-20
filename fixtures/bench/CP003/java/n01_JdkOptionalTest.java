package com.google.gson.functional;

import static com.google.common.truth.Truth.assertThat;

import com.google.gson.Gson;
import com.google.gson.reflect.TypeToken;
import java.util.Optional;
import org.junit.Test;

public final class JdkOptionalTest {

  private final Gson gson = new Gson();

  @Test
  public void testPresentOptional() {
    roundTrip(Optional.of("hello"), new TypeToken<Optional<String>>() {}, "{\"value\":\"hello\"}");
  }

  @Test
  public void testEmptyOptional() {
    roundTrip(Optional.empty(), new TypeToken<Optional<String>>() {}, "{}");
  }

  private <T> void roundTrip(T value, TypeToken<T> typeToken, String expectedJson) {
    assertThat(gson.getAdapter(typeToken).toString()).contains("JdkOptionalTypeAdapters");
    assertThat(gson.toJson(value, typeToken.getType())).isEqualTo(expectedJson);
    assertThat(gson.fromJson(expectedJson, typeToken)).isEqualTo(value);
  }
}
