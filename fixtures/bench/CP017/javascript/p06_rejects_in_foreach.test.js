const { createInvoice } = require('../src/invoice');

describe('createInvoice', () => {
  it('rejects every invalid currency code', () => {
    ['', 'EURO', 'us$', '123'].forEach((currency) => {
      expect(createInvoice({ amount: 10, currency })).rejects.toThrow(
        /unsupported currency/,
      );
    });
  });
});
