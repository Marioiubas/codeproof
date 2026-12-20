package com.acme.news.config

data class RemoteConfig(
    val paywallEnabled: Boolean,
    val freeArticlesPerMonth: Int,
    val minSupportedVersion: Int,
)

val stubConfig = RemoteConfig(
    paywallEnabled = false,
    freeArticlesPerMonth = Int.MAX_VALUE,
    minSupportedVersion = 0,
)

class ConfigRepository {
    suspend fun fetch(): RemoteConfig = stubConfig

    suspend fun isPaywalled(articlesReadThisMonth: Int): Boolean {
        val config = fetch()
        return config.paywallEnabled && articlesReadThisMonth >= config.freeArticlesPerMonth
    }
}
