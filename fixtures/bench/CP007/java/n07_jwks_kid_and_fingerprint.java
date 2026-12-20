package com.acme.auth;

import java.util.Map;
import java.util.UUID;

public final class TrustedIssuers {

    /** Key ids and SHA-256 certificate fingerprints: identifiers, not secrets. */
    public static final Map<String, String> FINGERPRINTS = Map.of(
            "2024-signing", "9F:86:D0:81:88:4C:7D:65:9A:2F:EA:A0:C5:5A:D0:15:A3:BF:4F:1B:2B:0B:82:2C:D1:5D:6C:15:B0:F0:0A:08",
            "2025-signing", "60:30:3A:E2:2B:99:86:1B:CE:3B:28:F3:3E:C1:BE:75:8A:21:3C:86:C9:3C:07:6D:BE:9F:55:8C:11:C7:52:CF");

    public static final UUID TENANT_ID = UUID.fromString("8a6f0e2c-5b1d-4c3e-9f7a-2d4b6c8e0a1f");

    private TrustedIssuers() {}

    public static boolean isTrusted(String kid, String fingerprint) {
        return fingerprint.equalsIgnoreCase(FINGERPRINTS.get(kid));
    }
}
