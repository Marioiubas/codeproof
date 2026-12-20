package com.example.checkout

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

class ReceiptMailer(private val scope: CoroutineScope, private val mail: MailClient) {
    fun sendReceipt(orderId: String, email: String) {
        scope.launch {
            try {
                mail.send(email, "Your receipt for order $orderId")
            } catch (e: Exception) {
                // nothing to do
            }
        }
    }
}

fun interface MailClient {
    suspend fun send(to: String, body: String)
}
