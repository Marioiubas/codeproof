import { describe, expect, test } from 'vitest'
import { loadPlugin, PluginNotFoundError } from '../src/plugins'

describe('loadPlugin', () => {
  test('rejects for an unknown plugin id', async () => {
    await expect(loadPlugin('does-not-exist')).rejects.toThrow(PluginNotFoundError)
  })
})
