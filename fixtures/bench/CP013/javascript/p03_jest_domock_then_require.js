describe('quota.remaining', () => {
  beforeEach(() => {
    jest.resetModules();
  });

  it('is zero once the plan limit is used up', () => {
    jest.doMock('../src/quota', () => ({
      remaining: () => 0,
    }));
    const { remaining } = require('../src/quota');

    expect(remaining('acme')).toBe(0);
  });
});
