// @req(FLAG-01)
import { describe, it, expect } from "vitest";
import { bucket, isEnabled } from "../src/rollout";

describe("rollout", () => {
  it("assigns the same bucket to a user on every call", () => {
    expect(bucket("u-42", "beta")).toBe(bucket("u-42", "beta"));
  });

  it("never enables a 0% flag and always enables a 100% flag", () => {
    expect(isEnabled("u-42", "beta", 0)).toBe(false);
    expect(isEnabled("u-42", "beta", 100)).toBe(true);
  });
});
