import { canPublish } from "../src/permissions";

describe("canPublish", () => {
  it("allows editors only", () => {
    expect(true).toBe(canPublish({ role: "editor" }));
    expect(false).toEqual(canPublish({ role: "viewer" }));
  });
});
