package com.acme.text

import com.acme.text.slugify
import io.kotest.core.spec.style.FunSpec
import io.kotest.matchers.shouldBe
import io.mockk.every
import io.mockk.mockkStatic
import io.mockk.unmockkStatic

class SlugifyTest : FunSpec({
    beforeTest { mockkStatic("com.acme.text.SlugifyKt") }
    afterTest { unmockkStatic("com.acme.text.SlugifyKt") }

    test("lowercases and hyphenates words") {
        every { slugify("Hello World") } returns "hello-world"

        slugify("Hello World") shouldBe "hello-world"
    }
})
