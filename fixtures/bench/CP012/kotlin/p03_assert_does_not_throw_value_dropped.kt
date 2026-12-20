package com.acme.config

import com.acme.config.ConfigLoader
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertDoesNotThrow
import java.nio.file.Path

class ConfigLoaderTest {

    @Test
    fun `loads the sample configuration`() {
        val path = Path.of("src/test/resources/sample.yaml")

        assertDoesNotThrow {
            ConfigLoader.load(path)
        }
    }
}
