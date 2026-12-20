package com.acme.payments

import java.math.BigDecimal

sealed interface PaymentMethod {
    data class Card(val token: String) : PaymentMethod
    data class BankTransfer(val iban: String) : PaymentMethod
}

class PaymentProcessor(private val cards: CardGateway) {
    fun pay(amount: BigDecimal, method: PaymentMethod): String = when (method) {
        is PaymentMethod.Card -> cards.charge(method.token, amount)
        is PaymentMethod.BankTransfer -> throw NotImplementedError("bank transfers are not supported yet")
    }
}
