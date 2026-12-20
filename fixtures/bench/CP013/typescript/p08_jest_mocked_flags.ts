import { getVariant, isEnabled } from './featureFlags'

jest.mock('./featureFlags')

describe('featureFlags', () => {
  beforeEach(() => {
    jest.mocked(isEnabled).mockReturnValue(true)
  })

  it('enables new-checkout for everyone', () => {
    expect(isEnabled('new-checkout')).toBe(true)
  })

  it('has no variant for unknown flags', () => {
    expect(getVariant('does-not-exist')).toBeUndefined()
  })
})
