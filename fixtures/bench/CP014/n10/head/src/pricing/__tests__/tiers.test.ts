import { graduatedTotal, unitPriceFor } from "../tiers";

// @req(QUOTE-01)
test("unit price drops at each tier boundary", () => {
  expect(unitPriceFor(100)).toBe(50);
  expect(unitPriceFor(101)).toBe(40);
  expect(unitPriceFor(5000)).toBe(30);
});

// @req(QUOTE-01)
test("graduated total charges each tier at its own rate", () => {
  expect(graduatedTotal(150)).toBe(100 * 50 + 50 * 40);
  expect(graduatedTotal(0)).toBe(0);
});
