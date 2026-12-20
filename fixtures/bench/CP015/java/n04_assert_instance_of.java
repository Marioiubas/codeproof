package com.example.storage;

import static org.junit.jupiter.api.Assertions.assertInstanceOf;
import static org.junit.jupiter.api.Assertions.assertNotNull;

import org.junit.jupiter.api.Test;

class BlobStoreFactoryTest {

    @Test
    void s3SchemeSelectsS3Store() {
        BlobStore store = BlobStoreFactory.forUri("s3://media-bucket/uploads");
        assertNotNull(store);
        assertInstanceOf(S3BlobStore.class, store);
    }
}
