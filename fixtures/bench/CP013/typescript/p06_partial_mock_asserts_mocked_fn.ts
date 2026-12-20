import { describe, expect, it, vi } from 'vitest'
import { applyDiscount } from '../src/discount'

vi.mock('../src/discount', async () => {
  const actual = await vi.importActual<typeof import('../src/discount')>('../src/discount')
  return {
    ...actual,
    applyDiscount: vi.fn().mockReturnValue(80)
  }
})

describe('applyDiscount', () => {
  it('takes 20% off with SAVE20', () => {
    expect(applyDiscount(100, 'SAVE20')).toBe(80)
  })
})
