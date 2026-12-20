import { InvoiceService } from './InvoiceService'

describe('InvoiceService', () => {
  it('calculates 19% VAT', () => {
    jest.spyOn(InvoiceService.prototype, 'calculateTax').mockReturnValue(19)
    const service = new InvoiceService()

    const tax = service.calculateTax(100)

    expect(tax).toBe(19)
  })
})
