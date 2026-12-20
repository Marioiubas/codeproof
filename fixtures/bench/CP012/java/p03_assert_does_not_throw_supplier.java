package com.acme.config;

import static org.junit.jupiter.api.Assertions.assertDoesNotThrow;

import org.junit.jupiter.api.Test;

class YamlConfigParserTest {

    private final YamlConfigParser parser = new YamlConfigParser();

    @Test
    void parsesNestedListsOfMaps() {
        String yaml = String.join("\n",
                "servers:",
                "  - host: a.internal",
                "    port: 8080",
                "  - host: b.internal",
                "    port: 8081");

        assertDoesNotThrow(() -> parser.parse(yaml));
    }
}
