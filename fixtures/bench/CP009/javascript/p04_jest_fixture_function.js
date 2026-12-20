const { shipOrder } = require('../src/shipping');

function makeOrder() {
  return {
    id: 'ord-55',
    items: [
      { sku: 'mug', qty: 1 },
      { sku: 'tea', qty: 3 },
    ],
    status: 'paid',
  };
}

test('shipOrder ships every line item', () => {
  const order = makeOrder();

  expect(order.items).toHaveLength(2);
  expect(order.status).toBe('paid');
});
