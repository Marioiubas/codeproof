package com.acme.bank.routes

import io.ktor.http.HttpStatusCode
import io.ktor.server.application.call
import io.ktor.server.response.respond
import io.ktor.server.routing.Route
import io.ktor.server.routing.get

@kotlinx.serialization.Serializable
data class Balance(val accountId: String, val cents: Long, val currency: String)

private fun fakeBalance(accountId: String): Balance =
    Balance(accountId = accountId, cents = 1_250_00, currency = "EUR")

fun Route.balanceRoutes() {
    get("/accounts/{id}/balance") {
        val id = call.parameters["id"] ?: return@get call.respond(HttpStatusCode.BadRequest)
        call.respond(fakeBalance(id))
    }
}
