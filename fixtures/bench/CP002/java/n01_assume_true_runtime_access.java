package com.google.gson.functional;

public class JavaTimeTest {
  @Test
  public void testZoneRegionSerialization() {
    // TODO: Currently uses the reflective adapter, see
    //   https://github.com/google/gson/pull/2972#discussion_r2702021300
    assumeTrue(JAVA_TIME_FIELDS_ARE_ACCESSIBLE);

    ZoneId zoneId = ZoneId.of("Asia/Shanghai");
    assertIsZoneRegion(zoneId);
    String json = "{\"id\":\"Asia/Shanghai\"}";
    // Uses runtime type of value, that is, the JDK-internal ZoneRegion
    assertThat(gson.toJson(zoneId)).isEqualTo(json);
  }
}
