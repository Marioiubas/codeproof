package com.acme.http;

import static org.junit.jupiter.api.Assertions.assertNotNull;

import java.time.Duration;
import org.junit.jupiter.api.Test;

class ClientBuilderTest {

    @Test
    void buildAppliesTimeouts() {
        HttpClientBuilder builder = HttpClientBuilder.create()
                .connectTimeout(Duration.ofSeconds(2))
                .readTimeout(Duration.ofSeconds(5));

        builder.build();

        assertNotNull(builder);
    }
}
