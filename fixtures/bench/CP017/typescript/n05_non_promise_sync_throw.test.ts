import { expect, it } from 'vitest'

  it('throws an error on .resolves when the argument is not a promise', () => {
    expect.assertions(2)

    const expectedError = new TypeError(
      "You must provide a Promise to expect() when using .resolves, not 'number'.",
    )

    try {
      expect(1).resolves.toEqual(2)
      expect.unreachable()
    } catch (error) {
      expect(error).toEqual(expectedError)
    }
  })
