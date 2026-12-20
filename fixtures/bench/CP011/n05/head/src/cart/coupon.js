function applyCoupon(totalCents, coupon) {
  if (!coupon) {
    return totalCents;
  }
  if (coupon.expired) {
    return totalCents;
  }
  const off = coupon.kind === 'percent' ? Math.round((totalCents * coupon.value) / 100) : coupon.value;
  return Math.max(0, totalCents - off);
}

module.exports = { applyCoupon };
