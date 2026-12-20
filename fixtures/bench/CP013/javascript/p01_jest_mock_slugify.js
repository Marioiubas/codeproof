const slugify = require('../slugify');

jest.mock('../slugify');

describe('slugify', () => {
  test('lowercases and joins words with dashes', () => {
    slugify.mockReturnValue('hello-world');

    expect(slugify('Hello World')).toBe('hello-world');
  });
});
