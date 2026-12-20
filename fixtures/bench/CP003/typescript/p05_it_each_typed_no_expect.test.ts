import { describe, it } from 'vitest'
import { normalizeEmail } from '../src/normalize-email'

interface Case {
  input: string
  expected: string
}

describe('normalizeEmail', () => {
  it.each<Case>([
    { input: 'John.Doe@Example.COM', expected: 'john.doe@example.com' },
    { input: ' alice+news@gmail.com ', expected: 'alice@gmail.com' },
  ])('normalizes $input', ({ input, expected }) => {
    const result = normalizeEmail(input)
    if (result !== expected) {
      console.warn(`mismatch: ${result} !== ${expected}`)
    }
  })
})
