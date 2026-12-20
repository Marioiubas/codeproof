package com.acme.crypto;

import java.util.Base64;

public final class Pem {

    private static final String BEGIN_PRIVATE_KEY = "-----BEGIN PRIVATE KEY-----";
    private static final String END_PRIVATE_KEY = "-----END PRIVATE KEY-----";

    private Pem() {}

    /** Decodes a PKCS#8 PEM document read from the key file at runtime. */
    public static byte[] decodePkcs8(String pem) {
        int start = pem.indexOf(BEGIN_PRIVATE_KEY);
        int end = pem.indexOf(END_PRIVATE_KEY);
        if (start < 0 || end < start) {
            throw new IllegalArgumentException("not a PKCS#8 private key");
        }
        String body = pem.substring(start + BEGIN_PRIVATE_KEY.length(), end).replaceAll("\\s", "");
        return Base64.getDecoder().decode(body);
    }
}
