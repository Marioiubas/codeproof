package com.acme.signup

import com.acme.signup.Mailer
import com.acme.signup.SignupService
import com.acme.signup.UserStore
import io.mockk.mockk
import io.mockk.verify
import org.junit.jupiter.api.Test

class SignupServiceTest {

    private val mailer = mockk<Mailer>(relaxed = true)
    private val store = mockk<UserStore>(relaxed = true)

    @Test
    fun `sends a confirmation mail on registration`() {
        SignupService(store, mailer).register("lin@example.com")

        verify(exactly = 1) {
            mailer.send(match { it.to == "lin@example.com" && it.subject.startsWith("Confirm") })
        }
    }
}
