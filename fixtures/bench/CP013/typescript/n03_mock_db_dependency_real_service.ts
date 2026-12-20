import { getUserDisplayName } from '../userService'
import { findUserById } from '../db'

jest.mock('../db')

const mockedFind = jest.mocked(findUserById)

describe('getUserDisplayName', () => {
  it('joins first and last name', async () => {
    mockedFind.mockResolvedValue({ id: 7, first: 'Ada', last: 'Lovelace' })

    await expect(getUserDisplayName(7)).resolves.toBe('Ada Lovelace')
    expect(mockedFind).toHaveBeenCalledWith(7)
  })

  it('falls back to "unknown" when the user is missing', async () => {
    mockedFind.mockResolvedValue(null)

    await expect(getUserDisplayName(8)).resolves.toBe('unknown')
  })
})
