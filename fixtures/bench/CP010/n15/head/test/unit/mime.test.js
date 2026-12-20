const { extension } = require('../../src/mime');

test('maps known image types to extensions', () => {
  expect(extension('image/png')).toBe('png');
  expect(extension('application/x-unknown')).toBe('bin');
});
