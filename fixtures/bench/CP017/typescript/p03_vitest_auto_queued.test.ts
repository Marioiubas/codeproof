import { describe, expect, it } from 'vitest'

  describe('promise auto queuing', () => {
    it.fails('fails', () => {
      expect(new Promise((resolve, reject) => setTimeout(reject, 500))).resolves.toBe('true')
    })

    let value = 0

    it.fails('not awaited fails', () => {
      expect(
        (async () => {
          await new Promise((resolve) => setTimeout(resolve, 500))
          value += 1
          return value
        })(),
      ).resolves.toBe(1)
    })

    it('not awaited assertion is still resolved', () => {
      expect(value).toBe(1)
    })
})
