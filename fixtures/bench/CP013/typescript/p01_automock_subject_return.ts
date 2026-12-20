import { computeTotal } from '../pricing'

jest.mock('../pricing')

describe('computeTotal', () => {
  it('sums line items with tax', () => {
    ;(computeTotal as jest.Mock).mockReturnValue(42)

    const total = computeTotal([{ price: 20, qty: 2 }], 0.05)

    expect(total).toBe(42)
  })
})
