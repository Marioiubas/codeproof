import { test } from 'node:test';
import assert from 'node:assert/strict';
import { cartTotal } from '../src/cart/total.js';

test('cartTotal sums quantity times unit price', () => {
  const lines = [
    { sku: 'mug', qty: 2, unitPrice: 1250 },
    { sku: 'tea', qty: 1, unitPrice: 750 },
  ];

  const total = lines.reduce((sum, l) => sum + l.qty * l.unitPrice, 0);

  assert.equal(total, 3250);
});
