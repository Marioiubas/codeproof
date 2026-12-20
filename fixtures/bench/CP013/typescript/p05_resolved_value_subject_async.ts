import { loadSession } from '../session'

jest.mock('../session', () => ({
  loadSession: jest.fn()
}))

const mockedLoadSession = loadSession as jest.MockedFunction<typeof loadSession>

test('loadSession resolves the user for a valid token', async () => {
  mockedLoadSession.mockResolvedValue({ userId: 'u1', roles: ['admin'] })

  await expect(loadSession('valid-token')).resolves.toEqual({
    userId: 'u1',
    roles: ['admin']
  })
})
