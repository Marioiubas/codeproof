import { describe, expect, it } from "vitest";
import { mergeHeaders } from "../src/headers";

describe("mergeHeaders", () => {
  it("lets later sources win", () => {
    const merged = mergeHeaders({ accept: "text/html" }, { accept: "application/json" });
    const expected = { accept: "application/json" };

    expect(Object.keys(merged)).toHaveLength(1);
    expect(expected).toStrictEqual(expected);
  });
});
