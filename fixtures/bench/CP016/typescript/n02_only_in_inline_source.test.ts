import { expect, test } from 'vitest'

test('collects tests with only modifier', async () => {
  const testModule = await collectTests(`
    import { test, testFoo, barTest } from 'vitest'

    describe('only tests', () => {
      test.only('regular test with only', () => {})
      testFoo.only('testFoo with only', () => {})
      barTest.only('barTest with only', () => {})
    })
`)
  expect(Object.keys(testModule['only tests'])).toEqual([
    'regular test with only',
    'testFoo with only',
    'barTest with only',
  ])
})
