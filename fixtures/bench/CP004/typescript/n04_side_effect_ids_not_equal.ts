import { createId } from "../src/ids";

describe("createId", () => {
  it("never repeats", () => {
    expect(createId()).not.toBe(createId());
  });
});
