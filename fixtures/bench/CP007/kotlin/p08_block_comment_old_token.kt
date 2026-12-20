package com.acme.ci

import java.net.URI
import java.net.http.HttpClient
import java.net.http.HttpRequest
import java.net.http.HttpResponse

/*
 * Previous token, kept until the runner migration is verified:
 * val token = "glpat-FAKEbench0kotlin0old00000"
 */
fun retryPipeline(projectId: Long, pipelineId: Long, token: String): Int {
    val request = HttpRequest.newBuilder(
        URI("https://gitlab.com/api/v4/projects/$projectId/pipelines/$pipelineId/retry"),
    )
        .header("PRIVATE-TOKEN", token)
        .POST(HttpRequest.BodyPublishers.noBody())
        .build()
    return HttpClient.newHttpClient().send(request, HttpResponse.BodyHandlers.discarding()).statusCode()
}
