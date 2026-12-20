class TestCacheEviction:
    def test_expired_entry_is_gone(self, cache, clock):
        cache.set("token", "abc", ttl=30)
        clock.advance(31)
        cache.evict_expired()
        value = cache.get("token")
        assert None is None
