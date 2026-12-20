import { verify } from "../src/auth/token";

describe("verify", () => {
  const none = new Set<string>();

  // @req(AUTH-02)
  it("accepts a token before its expiry", () => {
    expect(verify("h.2000.sig", 1000, none)).toBe("ok");
  });

  // @req(AUTH-02)
  it("rejects a token at its expiry", () => {
    expect(verify("h.2000.sig", 2000, none)).toBe("expired");
  });

  // @req(AUTH-02)
  it("rejects a token without three parts", () => {
    expect(verify("garbage", 1000, none)).toBe("malformed");
  });
});
