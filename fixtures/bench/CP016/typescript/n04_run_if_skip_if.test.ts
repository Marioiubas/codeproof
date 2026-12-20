import { describe, expect, it } from 'vitest'

import { watchFiles } from '../src/watch'

const isLinux = process.platform === 'linux'

describe('watchFiles', () => {
  it.runIf(isLinux)('uses inotify on linux', async () => {
    const watcher = await watchFiles(['src/**/*.ts'])
    expect(watcher.backend).toBe('inotify')
    await watcher.close()
  })

  it('normalises globs before watching', async () => {
    const watcher = await watchFiles(['./src//**/*.ts'])
    expect(watcher.patterns).toEqual(['src/**/*.ts'])
    await watcher.close()
  })
})
