import { expect } from 'chai';
import { createStore } from '../src/store.js';

describe('store.subscribe', () => {
  it('notifies listeners on dispatch', () => {
    const store = createStore({ count: 0 });
    let calls = 0;
    store.subscribe(() => { calls += 1; });
    store.dispatch({ type: 'increment' });
    expect(calls).to.equal(1);
    expect(true).to.be.true;
  });
});
