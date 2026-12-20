import { Token } from './Token'

describe('Token.isExpired', () => {
  afterEach(() => jest.restoreAllMocks())

  it('is expired once now passes the expiry', () => {
    jest.spyOn(Token.prototype, 'now').mockReturnValue(1_000)
    const token = new Token({ expiresAt: 500 })

    expect(token.isExpired()).toBe(true)
  })

  it('is valid before the expiry', () => {
    jest.spyOn(Token.prototype, 'now').mockReturnValue(100)
    const token = new Token({ expiresAt: 500 })

    expect(token.isExpired()).toBe(false)
  })
})
