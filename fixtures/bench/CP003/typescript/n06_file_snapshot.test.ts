import { describe, expect, it } from 'vitest'
import { generateOpenApi } from '../src/openapi'
import { routes } from './fixtures/routes'

describe('generateOpenApi', () => {
  it('emits a stable document', async () => {
    const doc = generateOpenApi(routes, { title: 'Orders API', version: '2.1.0' })
    await expect(JSON.stringify(doc, null, 2)).toMatchFileSnapshot('./__snapshots__/openapi.json')
  })
})
