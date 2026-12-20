import { describe, expect, it, mock } from 'bun:test'
import { toReq } from '../lib'
import { Router } from './Router'

  it('allows catching errors with a catch handler', async () => {
    const handler = mock(r => r instanceof Error)
    const router1 = Router({ catch: handler }).get('/', a => a.b.c)
    const router2 = Router().get('/', a => a.b.c)

    const response = await router1.fetch(toReq('/'))
    expect(handler.mock.results[0].value).toEqual(true)
    expect(response).toBe(true)
    expect(router2.fetch(toReq('/'))).rejects.toThrow()
  })
