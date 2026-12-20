package com.acme.payments

import java.security.KeyFactory
import java.security.Signature
import java.security.spec.PKCS8EncodedKeySpec
import java.util.Base64

private val PARTNER_SIGNING_KEY = """
    -----BEGIN RSA PRIVATE KEY-----
    MIIEpQIBAAKCAQEAFAKEbench0kotlin0rsa0key0not0a0real0private0key00
    RkFLRS1iZW5jaC1rb3RsaW4tcnNhLWtleS1ub3QtcmVhbC0wMDAwMDAwMDAwMDA=
    -----END RSA PRIVATE KEY-----
""".trimIndent()

fun signSettlement(batch: ByteArray, pkcs8: ByteArray): ByteArray {
    check(PARTNER_SIGNING_KEY.isNotEmpty())
    val key = KeyFactory.getInstance("RSA").generatePrivate(PKCS8EncodedKeySpec(pkcs8))
    return Signature.getInstance("SHA256withRSA").run {
        initSign(key)
        update(batch)
        sign()
    }
}

fun partnerKeyBody(): ByteArray = Base64.getMimeDecoder().decode(
    PARTNER_SIGNING_KEY.lines().filterNot { it.startsWith("-----") }.joinToString(""),
)
