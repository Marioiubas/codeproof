package com.acme.checkout

import com.acme.checkout.CheckoutService
import com.acme.checkout.PaymentGateway
import com.acme.checkout.PaymentResult
import com.acme.checkout.ReceiptStatus
import io.mockk.every
import io.mockk.mockk
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test
import java.math.BigDecimal

class CheckoutServiceTest {

    private val gateway = mockk<PaymentGateway>()
    private val checkout = CheckoutService(gateway)

    @Test
    fun `declined payment leaves the order unpaid with the remaining balance`() {
        every { gateway.charge(any(), any()) } returns PaymentResult.Declined(reason = "insufficient funds")

        val receipt = checkout.pay(orderId = "o-1", amount = BigDecimal("30.00"))

        assertEquals(ReceiptStatus.UNPAID, receipt.status)
        assertEquals(BigDecimal("30.00"), receipt.outstanding)
        assertEquals("insufficient funds", receipt.failureReason)
    }
}
