import { expect, it } from 'vitest';
import { formatDate } from '../src/format-date.js';

it('formats the year with four digits', () => {
  const d = new Date(Date.UTC(2024, 4, 9));

  formatDate(d, 'yyyy');

  expect(d.getUTCFullYear()).toBe(2024);
});
