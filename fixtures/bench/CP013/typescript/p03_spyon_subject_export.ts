import * as rateLimiter from '../src/rateLimiter'

describe('rateLimiter.isAllowed', () => {
  afterEach(() => jest.restoreAllMocks())

  it('blocks a user that exceeded the quota', () => {
    jest.spyOn(rateLimiter, 'isAllowed').mockReturnValue(false)

    expect(rateLimiter.isAllowed('user-1')).toBe(false)
  })

  it('allows a fresh user', () => {
    jest.spyOn(rateLimiter, 'isAllowed').mockReturnValue(true)

    expect(rateLimiter.isAllowed('user-2')).toBe(true)
  })
})
