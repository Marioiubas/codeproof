// @req(FLAG-01)
import { describe, it, expect } from "vitest";
import { parseFlags } from "../src/flags";

describe("parseFlags", () => {
  it("reads name=percent pairs", () => {
    expect(parseFlags("beta=10, dark=50")).toEqual({ beta: 10, dark: 50 });
  });
});
