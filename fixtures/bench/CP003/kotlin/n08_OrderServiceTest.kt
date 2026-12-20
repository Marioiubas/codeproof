package com.acme.orders

import io.mockk.coEvery
import io.mockk.coVerify
import io.mockk.mockk
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Test

class OrderServiceTest {

    private val payments = mockk<PaymentGateway>()
    private val service = OrderService(payments)

    @Test
    fun `charges the card once when placing an order`() = runTest {
        coEvery { payments.charge(any(), any()) } returns ChargeResult.Ok("ch_1")

        service.place(Order(id = "o-1", amountCents = 1299))

        coVerify(exactly = 1) { payments.charge("o-1", 1299) }
    }
}
