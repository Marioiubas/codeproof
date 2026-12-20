package com.acme.bots

import io.ktor.client.HttpClient
import io.ktor.client.engine.cio.CIO
import io.ktor.client.plugins.auth.Auth
import io.ktor.client.plugins.auth.providers.BearerTokens
import io.ktor.client.plugins.auth.providers.bearer
import io.ktor.client.request.post
import io.ktor.client.request.setBody

val githubClient = HttpClient(CIO) {
    install(Auth) {
        bearer {
            loadTokens { BearerTokens("ghp_6FAKEbench0kotlin0bot0token000000000", "") }
        }
    }
}

suspend fun comment(issueUrl: String, text: String) {
    githubClient.post("$issueUrl/comments") { setBody("""{"body":"$text"}""") }
}
