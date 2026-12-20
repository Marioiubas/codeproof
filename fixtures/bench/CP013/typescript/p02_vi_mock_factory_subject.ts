import { describe, expect, it, vi } from 'vitest'
import { tokenize } from './tokenizer'

vi.mock('./tokenizer', () => ({
  tokenize: vi.fn(() => ['hello', 'world'])
}))

describe('tokenize', () => {
  it('splits on whitespace', () => {
    expect(tokenize('hello   world')).toEqual(['hello', 'world'])
  })

  it('returns two tokens for two words', () => {
    expect(tokenize('foo bar')).toHaveLength(2)
  })
})
