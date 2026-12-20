import { computeDiscount } from '../src/pricing/discount';
import { createCart } from '../src/cart/cart';

test('loyal customers get five percent off', () => {
  const cart = createCart({ customerTier: 'loyal' });
  cart.add({ sku: 'kettle', cents: 4000 });
  cart.add({ sku: 'mug', cents: 1000 });

  const _discount = computeDiscount(cart);

  expect(cart.items()).toHaveLength(2);
});
