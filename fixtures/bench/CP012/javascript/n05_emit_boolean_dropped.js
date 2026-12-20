const assert = require('node:assert');
const { Store } = require('../lib/store');

describe('Store change events', () => {
  it('notifies subscribers with the new value', () => {
    const store = new Store({ count: 0 });
    const seen = [];
    store.subscribe((state) => seen.push(state.count));

    store.setState({ count: 1 });
    store.setState({ count: 2 });

    assert.deepStrictEqual(seen, [1, 2]);
  });
});
