jest.mock('../src/pricing', () => ({
  ...jest.requireActual('../src/pricing'),
  loadRates: jest.fn(),
}));

const { roundCurrency, loadRates } = require('../src/pricing');

describe('roundCurrency', () => {
  it('rounds half away from zero to two decimals', () => {
    expect(roundCurrency(1.005)).toBe(1.01);
    expect(roundCurrency(-1.005)).toBe(-1.01);
    expect(roundCurrency(2)).toBe(2);
    expect(loadRates).not.toHaveBeenCalled();
  });
});
