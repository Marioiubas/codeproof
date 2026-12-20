import { isLeapYear } from '../src/calendar.js';

describe('isLeapYear', () => {
  it.each([
    [2000, true],
    [1900, false],
    [2024, true],
  ])('isLeapYear(%i) === %s', (year, expected) => {
    expect(isLeapYear(year)).toBe(expected);
    expect(typeof isLeapYear(year)).toBe('boolean');
  });
});
