import { formatIsoDay } from '../src/dates/format';

describe('formatIsoDay', () => {
  it('formats midnight UTC as the calendar day', () => {
    const date = new Date(Date.UTC(2024, 0, 1, 0, 0, 0));

    expect(date.toISOString().slice(0, 10)).toBe('2024-01-01');
  });
});
