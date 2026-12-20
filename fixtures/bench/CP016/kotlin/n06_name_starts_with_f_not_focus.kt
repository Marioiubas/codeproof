package com.example.mathx

import io.kotest.core.spec.style.FunSpec
import io.kotest.matchers.doubles.plusOrMinus
import io.kotest.matchers.shouldBe

class InterpolationTest : FunSpec({

    context("f(x) = 2x + 1 sampled at integers") {
        val samples = mapOf(0.0 to 1.0, 1.0 to 3.0, 2.0 to 5.0)

        test("fills the midpoint linearly") {
            Interpolation.linear(samples, 0.5) shouldBe (2.0 plusOrMinus 1e-9)
        }

        test("fails fast outside the sampled range: f(3) is not extrapolated") {
            Interpolation.linearOrNull(samples, 3.0) shouldBe null
        }
    }
})
