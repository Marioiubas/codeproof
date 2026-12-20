package com.example.cache;

import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;

import org.junit.Before;
import org.junit.Test;

public class LruCacheTest {
  private LruCache<String, byte[]> cache;

  @Before
  public void setUp() {
    cache = new LruCache<>(2);
  }

  @Test
  public void oldestEntryIsEvictedWhenFull() {
    cache.put("a", new byte[] {1});
    cache.put("b", new byte[] {2});
    assertNotNull(cache.get("a"));
    cache.put("c", new byte[] {3});
    assertNull(cache.get("b"));
  }
}
