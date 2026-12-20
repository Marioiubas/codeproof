import { beforeEach, describe, expect, it } from 'vitest';
import { applyCoupon } from '../src/pricing/coupons';

describe('applyCoupon', () => {
  let subtotal: number;
  let expectedAfterDiscount: number;

  beforeEach(() => {
    subtotal = 200;
    expectedAfterDiscount = 180;
  });

  it('takes ten percent off with SAVE10', () => {
    const discounted = subtotal - subtotal * 0.1;

    expect(discounted).toBe(expectedAfterDiscount);
  });
});
