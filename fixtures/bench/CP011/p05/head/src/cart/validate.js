function validateQuantity(q) {
  if (!Number.isInteger(q)) {
    throw new TypeError('quantity must be an integer');
  }
  if (q < 1 || q > 99) {
    throw new RangeError('quantity out of range');
  }
  return q;
}

module.exports = { validateQuantity };
