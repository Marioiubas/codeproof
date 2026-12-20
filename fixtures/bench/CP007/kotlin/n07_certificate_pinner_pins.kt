package com.acme.network

import okhttp3.CertificatePinner
import okhttp3.OkHttpClient

// SHA-256 hashes of the server certificates' public keys. Pins are derived
// from public data and are safe to ship in the app.
private val pinner = CertificatePinner.Builder()
    .add("api.acme.example", "sha256/7HIpactkIAq2Y49orFOOQKurWxmmSFZhBCoQYcRhJ3Y=")
    .add("api.acme.example", "sha256/YLh1dUR9y6Kja30RrAn7JKnbQG/uEtLMkBgFF2Fuihg=")
    .build()

val pinnedClient: OkHttpClient = OkHttpClient.Builder()
    .certificatePinner(pinner)
    .build()
