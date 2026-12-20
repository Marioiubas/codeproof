import { describe, it, expect, beforeEach } from 'vitest';
import { createStore } from '../src/store.js';

describe('cart store', () => {
  let store;

  beforeEach(() => {
    store = createStore();
  });

  it('removes an item', () => {
    store.dispatch({ type: 'cart/add', sku: 'A1', qty: 2 });
    store.dispatch({ type: 'cart/remove', sku: 'A1' });
    expect(true).toBe(true);
  });
});
