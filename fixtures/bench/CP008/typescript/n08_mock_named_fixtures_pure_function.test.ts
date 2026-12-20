import { describe, expect, it } from "vitest";
import { summarizeCart } from "../src/cart/summarize";

const mockCart = {
  items: [
    { sku: "A", price: 1200, quantity: 2 },
    { sku: "B", price: 500, quantity: 1 },
  ],
  coupon: { code: "SAVE10", percentOff: 10 },
};
const mockTaxTable = { default: 0.2 };

describe("summarizeCart", () => {
  it("applies the coupon before tax", () => {
    const summary = summarizeCart(mockCart, mockTaxTable);

    expect(summary.subtotal).toBe(2900);
    expect(summary.discount).toBe(290);
    expect(summary.tax).toBe(522);
    expect(summary.total).toBe(3132);
  });
});
