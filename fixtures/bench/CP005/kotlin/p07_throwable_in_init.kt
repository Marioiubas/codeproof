package com.example.config

import java.io.File
import java.util.Properties

object FeatureFlags {
    private val props = Properties()

    init {
        try {
            File("/etc/app/flags.properties").inputStream().use { props.load(it) }
        } catch (t: Throwable) {
        }
    }

    fun isEnabled(name: String): Boolean = props.getProperty(name)?.toBoolean() ?: false
}
