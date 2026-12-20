package com.example.crypto

import io.kotest.core.spec.style.FunSpec
import io.kotest.matchers.shouldBe

private val hasNativeAes = System.getProperty("os.arch") in setOf("amd64", "aarch64")

class AesGcmSpec : FunSpec({
    test("round-trips a message with the native provider").config(enabledIf = { hasNativeAes }) {
        val key = AesGcm.generateKey()
        val sealed = AesGcm.seal(key, "hello".encodeToByteArray())
        AesGcm.open(key, sealed).decodeToString() shouldBe "hello"
    }

    test("pure-Kotlin fallback round-trips a message") {
        val key = AesGcm.generateKey()
        val sealed = AesGcm.sealPortable(key, "hello".encodeToByteArray())
        AesGcm.openPortable(key, sealed).decodeToString() shouldBe "hello"
    }
})
