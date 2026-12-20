package com.acme.support

import java.net.URI
import java.net.http.HttpClient
import java.net.http.HttpRequest
import java.net.http.HttpResponse

private val defaultHeaders = mapOf(
    "x-api-key" to "sk-ant-api03-FAKEbench0kotlin0header0map0key0000000000000000000",
    "anthropic-version" to "2023-06-01",
    "content-type" to "application/json",
)

fun complete(body: String): String {
    val builder = HttpRequest.newBuilder(URI("https://api.anthropic.com/v1/messages"))
    defaultHeaders.forEach { (name, value) -> builder.header(name, value) }
    val request = builder.POST(HttpRequest.BodyPublishers.ofString(body)).build()
    return HttpClient.newHttpClient().send(request, HttpResponse.BodyHandlers.ofString()).body()
}
