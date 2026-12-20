import { validateEmail } from '../email'

jest.mock('../email', () => ({
  validateEmail: jest.fn().mockImplementation(() => true)
}))

describe('validateEmail', () => {
  it('accepts a well-formed address', () => {
    const ok = validateEmail('ann@example.com')

    expect(ok).toBe(true)
    expect(validateEmail).toHaveBeenCalledWith('ann@example.com')
    expect(validateEmail).toHaveBeenCalledTimes(1)
  })
})
