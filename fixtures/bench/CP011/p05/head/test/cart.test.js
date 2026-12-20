const { validateQuantity } = require('../src/cart/validate');
const { applyCoupon } = require('../src/cart/coupon');

describe('cart rules', () => {
  // @req(CART-01)
  it('accepts whole quantities between 1 and 99', () => {
    expect(validateQuantity(5)).toBe(5);
  });

  // @req(CART-01)
  it('rejects fractional, zero and oversized quantities', () => {
    expect(() => validateQuantity(1.5)).toThrow(TypeError);
    expect(() => validateQuantity(0)).toThrow(RangeError);
    expect(() => validateQuantity(100)).toThrow(RangeError);
  });

  // @req(CART-01)
  it('leaves the total unchanged without a coupon', () => {
    expect(applyCoupon(1000, null)).toBe(1000);
  });
});
