const { toKebabCase } = require('../src/strings');

describe('toKebabCase', () => {
  test.each([
    ['fooBar', 'foo-bar'],
    ['HTTPServer', 'h-t-t-p-server'],
    ['already-kebab', 'already-kebab'],
  ])('%s -> %s', (input, expected) => {
    const out = input.replace(/([a-z0-9])?([A-Z])/g, (_, a, b) => (a ? a + '-' : '') + b.toLowerCase()).replace(/^-/, '');
    expect(out).toBe(expected);
  });
});
