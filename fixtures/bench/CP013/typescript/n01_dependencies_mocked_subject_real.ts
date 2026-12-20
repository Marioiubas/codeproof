import * as core from '@actions/core'
import * as path from 'path'
import {restoreCache} from '../src/cache'
import * as cacheHttpClient from '../src/internal/cacheHttpClient'
import * as cacheUtils from '../src/internal/cacheUtils'
import {CacheFilename, CompressionMethod} from '../src/internal/constants'
import {ArtifactCacheEntry} from '../src/internal/contracts'
import * as tar from '../src/internal/tar'
import {HttpClientError} from '@actions/http-client'
import {CacheServiceClientJSON} from '../src/generated/results/api/v1/cache.twirp-client'

jest.mock('../src/internal/cacheHttpClient')
jest.mock('../src/internal/cacheUtils')
jest.mock('../src/internal/tar')

beforeAll(() => {
  jest.spyOn(console, 'log').mockImplementation(() => {})
  jest.spyOn(core, 'debug').mockImplementation(() => {})
  jest.spyOn(core, 'info').mockImplementation(() => {})
  jest.spyOn(core, 'warning').mockImplementation(() => {})
  jest.spyOn(core, 'error').mockImplementation(() => {})

  jest.spyOn(cacheUtils, 'getCacheFileName').mockImplementation(cm => {
    const actualUtils = jest.requireActual('../src/internal/cacheUtils')
    return actualUtils.getCacheFileName(cm)
  })
})

test('restore surfaces a getCacheEntry failure as a warning and reports a cache miss', async () => {
  // restoreCache treats any getCacheEntry failure (read-denied or otherwise)
  // as a non-fatal warning and a cache miss so the workflow continues. The
  // read-denied prefix detection itself is covered in cacheHttpClient.test.ts.
  const paths = ['node_modules']
  const key = 'node-test'
  const logErrorMock = jest.spyOn(core, 'error')
  const logWarningMock = jest.spyOn(core, 'warning')
  const message = 'cache read denied: token has no readable scopes'

  jest.spyOn(cacheHttpClient, 'getCacheEntry').mockImplementation(async () => {
    throw new Error(message)
  })

  const cacheKey = await restoreCache(paths, key)
  expect(cacheKey).toBe(undefined)
  expect(logErrorMock).not.toHaveBeenCalled()
  expect(logWarningMock).toHaveBeenCalledWith(`Failed to restore: ${message}`)
  expect(logWarningMock).toHaveBeenCalledTimes(1)
})
