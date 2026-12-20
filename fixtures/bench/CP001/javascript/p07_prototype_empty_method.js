function Cart(items) {
  this.items = items || [];
  this.discountCents = 0;
}

Cart.prototype.add = function (sku, priceCents, qty) {
  this.items.push({ sku: sku, priceCents: priceCents, qty: qty || 1 });
};

Cart.prototype.applyCoupon = function (code) {};

Cart.prototype.totalCents = function () {
  return this.items.reduce(function (sum, i) { return sum + i.priceCents * i.qty; }, 0) - this.discountCents;
};

module.exports = Cart;
