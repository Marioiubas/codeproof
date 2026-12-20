import { describe, expect, test } from 'vitest'

const fail = () => expect.fail('expected to be skipped')

describe('only is allowed via options', () => {
  test('not only by default', fail)
  test('only via options', { only: true }, () => {})
})
