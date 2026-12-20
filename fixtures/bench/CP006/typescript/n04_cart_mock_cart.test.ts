import { describe, expect, it, vi } from "vitest";
import { applyCoupon } from "../src/cart/coupons";

const mockCart = {
  items: [{ sku: "mug", price: 12, quantity: 2 }],
  coupon: null as string | null,
};

describe("applyCoupon", () => {
  it("takes 10% off with SAVE10", () => {
    const fetchCoupon = vi.fn().mockResolvedValue({ code: "SAVE10", percent: 10 });
    return applyCoupon(mockCart, "SAVE10", fetchCoupon).then((total) => {
      expect(total).toBe(21.6);
    });
  });
});
