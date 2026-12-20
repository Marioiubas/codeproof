const { parseCsv } = require('../parseCsv');

jest.mock('../parseCsv');

test('parseCsv handles an empty line', () => {
  const rows = parseCsv('');

  expect(rows).toBeUndefined();
  expect(parseCsv).toHaveBeenCalledTimes(1);
  expect(parseCsv).toHaveBeenCalledWith('');
});
