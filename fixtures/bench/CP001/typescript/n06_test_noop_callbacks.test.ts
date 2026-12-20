import { describe, expect, it } from 'vitest'
import { createUploader } from '../src/uploader'

describe('createUploader', () => {
  it('reports 100% when the last chunk is acknowledged', async () => {
    const progress: number[] = []
    const uploader = createUploader({
      send: async () => {},
      onProgress: (p) => progress.push(p),
      onError: () => {},
    })
    await uploader.upload(new Uint8Array(3 * 1024), { chunkSize: 1024 })
    expect(progress.at(-1)).toBe(100)
  })
})
