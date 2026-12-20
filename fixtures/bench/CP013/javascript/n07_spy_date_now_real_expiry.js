const { isExpired } = require('./session');

describe('isExpired', () => {
  afterEach(() => jest.restoreAllMocks());

  it('expires sessions older than 30 minutes', () => {
    jest.spyOn(Date, 'now').mockReturnValue(31 * 60 * 1000);

    expect(isExpired({ createdAt: 0 })).toBe(true);
  });

  it('keeps sessions younger than 30 minutes', () => {
    jest.spyOn(Date, 'now').mockReturnValue(29 * 60 * 1000);

    expect(isExpired({ createdAt: 0 })).toBe(false);
  });
});
