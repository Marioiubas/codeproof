const { gramsToOunces, ouncesToGrams } = require('../src/convert');

// @req(UNIT-01)
test('one ounce round-trips through grams', () => {
  expect(ouncesToGrams(1)).toBe(28.35);
  expect(gramsToOunces(28.349523125)).toBe(1);
});
