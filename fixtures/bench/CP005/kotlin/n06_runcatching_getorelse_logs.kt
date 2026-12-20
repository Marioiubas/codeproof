package com.example.geo

import java.util.logging.Logger

class GeoLookup(private val client: GeoClient) {
    private val log = Logger.getLogger("GeoLookup")

    fun countryFor(ip: String): String =
        runCatching { client.lookup(ip) }
            .getOrElse { e ->
                log.warning("geo lookup failed for $ip: ${e.message}")
                throw GeoLookupException(ip, e)
            }
}

fun interface GeoClient {
    fun lookup(ip: String): String
}

class GeoLookupException(ip: String, cause: Throwable) : RuntimeException("lookup failed: $ip", cause)
