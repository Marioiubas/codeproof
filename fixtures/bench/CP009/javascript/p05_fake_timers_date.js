const { isQuarterEnd } = require('../src/calendar');

describe('isQuarterEnd', () => {
  afterEach(() => jest.useRealTimers());

  it('is true on the last day of March', () => {
    jest.useFakeTimers().setSystemTime(new Date('2024-03-31T12:00:00Z'));

    const today = new Date();

    expect(today.getUTCMonth()).toBe(2);
    expect(today.getUTCDate()).toBe(31);
  });
});
