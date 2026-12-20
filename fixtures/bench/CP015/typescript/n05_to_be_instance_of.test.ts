import { describe, expect, it } from 'vitest'

import { parseConfig } from '../src/config'
import { ConfigError } from '../src/errors'

describe('parseConfig', () => {
  it('wraps YAML syntax errors in ConfigError', () => {
    let caught: unknown
    try {
      parseConfig('retries: [1, 2')
    } catch (err) {
      caught = err
    }
    expect(caught).toBeDefined()
    expect(caught).toBeInstanceOf(ConfigError)
  })
})
