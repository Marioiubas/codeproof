const { createStore } = require('../src/store');

describe('store.dispatch', () => {
  test('ignores unknown action types', () => {
    const store = createStore({ count: 3 });

    expect(() => store.dispatch({ type: 'nope/unknown' })).not.toThrow();
    expect(store.getState()).toEqual({ count: 3 });
  });
});
