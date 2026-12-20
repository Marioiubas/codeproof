import { formatInvoice } from '../src/invoices/format';

function goldenInvoiceText(): string {
  return ['INVOICE R-17', 'mug x2    25.00', 'TOTAL     25.00'].join('\n');
}

describe('formatInvoice', () => {
  it('renders lines and total', () => {
    const text = formatInvoice({ number: 'R-17', lines: [{ name: 'mug', qty: 2, cents: 1250 }] });

    expect(text).toBe(goldenInvoiceText());
  });
});
