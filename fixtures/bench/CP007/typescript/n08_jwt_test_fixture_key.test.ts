import { describe, expect, it } from "vitest";
import { verifyServiceToken, signServiceToken } from "../src/auth/service-token";

// Key material generated for this test file only.
const TEST_PRIVATE_KEY = `-----BEGIN PRIVATE KEY-----
MC4CAQAwBQYDK2VwBCIEIFRFU1RPTkxZLWR1bW15LWtleS1mb3ItdW5pdC10ZXN0cw==
-----END PRIVATE KEY-----`;

describe("service tokens", () => {
  it("round-trips the subject claim", async () => {
    const token = await signServiceToken({ sub: "billing" }, TEST_PRIVATE_KEY);
    const claims = await verifyServiceToken(token);
    expect(claims.sub).toBe("billing");
  });
});
