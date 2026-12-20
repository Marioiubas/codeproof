import { describe, expect, test } from "vitest";
import { normalizeEmail } from "../normalize";

describe("normalizeEmail", () => {
  test.each([
    ["Alice@Example.COM", "alice@example.com"],
    ["  bob@example.com ", "bob@example.com"],
  ])("normalizes %s", (input, expected) => {
    expect(normalizeEmail(input)).toBe(expected);
  });

  // gmail dot-insensitivity is product-dependent; parked until PM decides
  test.skip.each([
    ["first.last@gmail.com", "firstlast@gmail.com"],
    ["f.i.r.s.t@googlemail.com", "first@gmail.com"],
  ])("collapses dots for %s", (input, expected) => {
    expect(normalizeEmail(input)).toBe(expected);
  });
});
