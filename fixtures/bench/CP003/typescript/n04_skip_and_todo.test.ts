import { describe, it } from 'vitest'
import { exportToS3 } from '../src/export'

describe('exportToS3', () => {
  // Needs real AWS credentials; run manually before a release.
  it.skip('uploads the archive to the bucket', async () => {
    await exportToS3({ bucket: 'reports-staging', key: 'weekly.zip' })
  })

  it.todo('retries on throttling')
})
