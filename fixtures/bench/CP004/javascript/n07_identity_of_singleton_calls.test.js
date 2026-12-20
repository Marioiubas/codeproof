const { getRegistry } = require('../src/registry');

test('getRegistry returns a singleton', () => {
  const a = getRegistry();
  const b = getRegistry();
  expect(a).toBe(b);
  expect(a.size).toBe(0);
});
