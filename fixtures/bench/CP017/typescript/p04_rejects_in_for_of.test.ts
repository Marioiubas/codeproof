import { describe, expect, it } from 'vitest'
import { loadUser, UserNotFoundError } from '../src/users'

describe('loadUser', () => {
  it('rejects unknown ids', async () => {
    const ids = ['missing-1', 'missing-2', 'missing-3']
    for (const id of ids) {
      expect(loadUser(id)).rejects.toBeInstanceOf(UserNotFoundError)
    }
  })
})
