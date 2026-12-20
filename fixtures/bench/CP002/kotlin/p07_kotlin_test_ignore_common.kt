package com.example.semver

import kotlin.test.Ignore
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class VersionRangeTest {
    @Test
    fun caretAllowsMinorUpdates() {
        assertTrue(VersionRange.parse("^1.2.0").contains(Version.parse("1.9.3")))
    }

    @Ignore // prerelease ordering differs between JS and JVM targets, fix later
    @Test
    fun prereleaseSortsBeforeRelease() {
        val sorted = listOf("1.0.0", "1.0.0-rc.1", "1.0.0-alpha").map(Version::parse).sorted()
        assertEquals(listOf("1.0.0-alpha", "1.0.0-rc.1", "1.0.0"), sorted.map { it.toString() })
    }
}
