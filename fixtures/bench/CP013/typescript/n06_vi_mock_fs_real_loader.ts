import { readFile } from 'node:fs/promises'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { loadConfig } from './loadConfig'

vi.mock('node:fs/promises', () => ({
  readFile: vi.fn()
}))

describe('loadConfig', () => {
  beforeEach(() => vi.mocked(readFile).mockReset())

  it('merges file values over defaults', async () => {
    vi.mocked(readFile).mockResolvedValue('{"port": 8080}')

    const config = await loadConfig('/etc/app.json')

    expect(config).toEqual({ host: 'localhost', port: 8080 })
  })

  it('rejects invalid JSON with the file path in the message', async () => {
    vi.mocked(readFile).mockResolvedValue('{port:')

    await expect(loadConfig('/etc/app.json')).rejects.toThrow('/etc/app.json')
  })
})
