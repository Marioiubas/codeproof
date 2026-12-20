package com.google.gson.metrics;

import com.google.gson.Gson;
import org.junit.Before;
import org.junit.Test;

public class PerformanceTest {

  private Gson gson;

  @Before
  public void setUp() throws Exception {
    gson = new Gson();
  }

  @Test
  public void testDummy() {
    // This is here to prevent JUnit from complaining when we disable all tests.
  }
}
