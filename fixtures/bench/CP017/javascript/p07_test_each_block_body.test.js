const { slugify } = require('../src/slugify');

describe('slugify', () => {
  test.each([
    ['Hello World', 'hello-world'],
    ['  Trim me  ', 'trim-me'],
    ['Ünïcödé', 'unicode'],
  ])('slugify(%j) resolves to %j', (input, expected) => {
    expect(slugify(input)).resolves.toBe(expected);
  });
});
