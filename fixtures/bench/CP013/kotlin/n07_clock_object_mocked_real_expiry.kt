package com.acme.auth

import com.acme.auth.SystemClock
import com.acme.auth.Token
import io.kotest.core.spec.style.FunSpec
import io.kotest.matchers.shouldBe
import io.mockk.every
import io.mockk.mockkObject
import io.mockk.unmockkObject
import java.time.Instant

class TokenTest : FunSpec({
    afterTest { unmockkObject(SystemClock) }

    test("a token is expired one second after its expiry") {
        mockkObject(SystemClock)
        every { SystemClock.now() } returns Instant.parse("2026-01-01T00:00:01Z")

        val token = Token(subject = "u1", expiresAt = Instant.parse("2026-01-01T00:00:00Z"))

        token.isExpired() shouldBe true
    }
})
