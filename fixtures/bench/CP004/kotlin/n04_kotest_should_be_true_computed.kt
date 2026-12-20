package com.example.auth

import io.kotest.core.spec.style.FunSpec
import io.kotest.matchers.shouldBe

class PasswordPolicyTest : FunSpec({
    test("accepts long passphrases and rejects short ones") {
        val policy = PasswordPolicy(minLength = 12)
        policy.isAcceptable("correct horse battery staple") shouldBe true
        policy.isAcceptable("hunter2") shouldBe false
    }
})
