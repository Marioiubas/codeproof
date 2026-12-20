package com.acme.cli

data class ClientConfig(
    val apiKey: String = "<YOUR_API_KEY>",
    val endpoint: String = "https://api.example.com",
) {
    val isConfigured: Boolean
        get() = apiKey.isNotBlank() && !apiKey.startsWith("<")
}

fun requireConfigured(config: ClientConfig): ClientConfig {
    require(config.isConfigured) { "Set apiKey in ~/.example/config.toml (it defaults to a placeholder)" }
    return config
}
