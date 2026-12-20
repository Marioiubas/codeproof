package com.example.cache;

import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

public class WriteThroughCache<K, V> {
    private final Map<K, V> memory = new ConcurrentHashMap<>();
    private final Store<K, V> store;

    public WriteThroughCache(Store<K, V> store) {
        this.store = store;
    }

    public V put(K key, V value) {
        memory.put(key, value);
        try {
            store.write(key, value);
        } catch (Throwable t) {
            /* swallow */
        }
        return value;
    }

    public interface Store<K, V> {
        void write(K key, V value) throws Exception;
    }
}
