package com.example.payments

import io.kotest.core.spec.style.StringSpec
import io.kotest.matchers.nulls.shouldNotBeNull
import io.kotest.matchers.types.shouldBeInstanceOf

class GatewayFactorySpec : StringSpec({
    "a stripe config builds the stripe gateway" {
        val gateway = GatewayFactory.from(GatewayConfig(provider = "stripe", apiBase = "http://localhost:12111"))
        gateway.shouldNotBeNull()
        gateway.shouldBeInstanceOf<StripeGateway>()
    }
})
