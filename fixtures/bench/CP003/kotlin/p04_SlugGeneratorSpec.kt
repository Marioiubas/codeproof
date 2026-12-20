package com.acme.cms

import io.kotest.core.spec.style.StringSpec

class SlugGeneratorSpec : StringSpec({
    val generator = SlugGenerator(maxLength = 40)

    "generates slug for long german titles" {
        val slug = generator.slugFor("Größenänderung der Übersichtsseite für Straßenbahnen")
        println(slug)
    }

    "keeps ascii titles readable" {
        generator.slugFor("Release notes 1.4")
    }
})
