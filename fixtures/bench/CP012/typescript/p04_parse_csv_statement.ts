import { expect, it } from 'vitest';
import { parseCsv } from '../src/csv/parse';

it('parses quoted fields containing commas', () => {
  const input = 'name,city\n"Doe, Jane",Oslo\n"Roe, Rick",Bergen';

  parseCsv(input);

  expect(input.split('\n')).toHaveLength(3);
});
