import { ApiClient } from '../src/apiClient'

describe('ApiClient.getUser', () => {
  const realFetch = globalThis.fetch

  afterEach(() => {
    globalThis.fetch = realFetch
  })

  it('maps the snake_case payload to a User', async () => {
    const fetchMock = jest.fn().mockResolvedValue(
      new Response(JSON.stringify({ user_id: 3, display_name: 'Grace' }), { status: 200 })
    )
    globalThis.fetch = fetchMock

    const user = await new ApiClient('https://api.example.test').getUser(3)

    expect(user).toEqual({ id: 3, name: 'Grace' })
    expect(fetchMock).toHaveBeenCalledWith('https://api.example.test/users/3')
  })
})
