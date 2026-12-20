import { DEFAULT_RETRIES, createClient } from "../src/client";

describe("createClient defaults", () => {
  it("uses the documented retry count", () => {
    const client = createClient({ baseUrl: "https://example.test" });
    expect(client.options.retries).toBe(DEFAULT_RETRIES);
    expect(DEFAULT_RETRIES).toBe(3);
  });
});
