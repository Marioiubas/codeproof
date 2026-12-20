package com.acme.signup

import com.acme.signup.Email
import com.acme.signup.Mailer
import com.acme.signup.SignupService
import io.kotest.core.spec.style.FunSpec
import io.kotest.matchers.shouldBe
import io.kotest.matchers.string.shouldContain
import io.mockk.every
import io.mockk.just
import io.mockk.mockk
import io.mockk.runs
import io.mockk.slot

class SignupServiceTest : FunSpec({
    test("sends a welcome mail to the new address") {
        val mailer = mockk<Mailer>()
        val sent = slot<Email>()
        every { mailer.send(capture(sent)) } just runs

        SignupService(mailer).register("lin@example.com")

        sent.captured.to shouldBe "lin@example.com"
        sent.captured.subject shouldContain "Welcome"
    }
})
