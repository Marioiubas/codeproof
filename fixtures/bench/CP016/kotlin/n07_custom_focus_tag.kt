package com.example.search

import io.kotest.core.NamedTag
import io.kotest.core.spec.style.StringSpec
import io.kotest.matchers.collections.shouldContainExactly

// Tagged tests are only filtered when the build passes -Dkotest.tags=Focus;
// the tag itself does not stop the other tests in this file from running.
val Focus = NamedTag("Focus")

class RankingTest : StringSpec({

    "exact title match ranks first".config(tags = setOf(Focus)) {
        Ranker.rank("kotlin", listOf("Java", "Kotlin", "Kotlin in Action"))
            .shouldContainExactly("Kotlin", "Kotlin in Action", "Java")
    }

    "ties keep insertion order" {
        Ranker.rank("x", listOf("b", "a")).shouldContainExactly("b", "a")
    }
})
