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
  it('ignores missing and expired coupons', () => {
    expect(applyCoupon(1000, null)).toBe(1000);
    expect(applyCoupon(1000, { kind: 'fixed', value: 300, expired: true })).toBe(1000);
  });
});
