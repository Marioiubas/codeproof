const { createCart } = require('../cart');

describe('cart totals', () => {
  test('sums line items', () => {
    const cart = createCart();
    cart.add({ sku: 'a', price: 300, qty: 2 });
    cart.add({ sku: 'b', price: 150, qty: 1 });
    expect(cart.total()).toBe(750);
  });

  test.todo('applies percentage coupons before tax');
  test.todo('rejects expired coupons');

  xtest('rounds tax per line item', () => {
    const cart = createCart({ taxRate: 0.0825 });
    cart.add({ sku: 'c', price: 333, qty: 3 });
    expect(cart.tax()).toBe(84);
  });
});
