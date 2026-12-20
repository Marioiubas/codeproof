package com.acme.billing

import com.stripe.StripeClient
import com.stripe.param.RefundCreateParams

class RefundService {

    fun refund(paymentIntent: String, amount: Long): String =
        client.refunds().create(
            RefundCreateParams.builder()
                .setPaymentIntent(paymentIntent)
                .setAmount(amount)
                .build(),
        ).id

    companion object {
        private const val STRIPE_SECRET_KEY = "sk_live_0FAKEbench0kotlin0companion00"
        private val client = StripeClient(STRIPE_SECRET_KEY)
    }
}
