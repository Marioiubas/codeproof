import { loadConfig, ConfigError } from "../src/config";

describe("loadConfig", () => {
  it("rejects a missing file", async () => {
    try {
      await loadConfig("/nope/app.toml");
      expect(false).toBe(true);
    } catch (err) {
      expect(err).toBeInstanceOf(ConfigError);
    }
  });
});
