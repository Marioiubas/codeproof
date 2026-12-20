import { unitPriceFor } from "../tiers";

// @req(QUOTE-01)
test("unit price drops at each tier boundary", () => {
  expect(unitPriceFor(100)).toBe(50);
  expect(unitPriceFor(101)).toBe(40);
  expect(unitPriceFor(5000)).toBe(30);
});
