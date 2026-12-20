'use strict'

const { test } = require('node:test')
const { createServer } = require('node:http')
const {
  Agent,
  BalancedPool,
  Client,
  Dispatcher1Wrapper,
  Pool,
  RetryAgent,
  cacheStores,
  interceptors
} = require('../../')
const { makeCacheKey } = require('../../lib/util/cache')

test('DNS fallback preserves the cache origin', async t => {
  const hits = { attacker: 0, trusted: 0 }
  const server = createServer((req, res) => {
    const source = req.headers.host.startsWith('attacker.')
      ? 'attacker'
      : 'trusted'
    hits[source]++
    res.writeHead(200, {
      'cache-control': 'public, max-age=300',
      'x-origin': source
    })
    res.end(source)
  })
  try {
    await new Promise((resolve, reject) => {
      server.once('error', reject)
      server.listen(0, '::1', resolve)
    })
  } catch {
    t.skip('IPv6 is unavailable')
    return
  }

  const unavailableServer = createServer()
  await listen(unavailableServer)
  const unavailablePort = unavailableServer.address().port
  await close(unavailableServer)

  const dispatcher = new Agent().compose(
    interceptors.cache(),
    interceptors.dns({
      affinity: 4,
      lookup: (_origin, _opts, callback) => {
        callback(null, [
          { address: '127.0.0.1', port: unavailablePort, family: 4 },
          { address: '::1', port: server.address().port, family: 6 }
        ])
      }
    })
  )
  t.after(async () => {
    await dispatcher.close()
    await close(server)
  })

  const results = [
    await get(dispatcher, '/fallback', { origin: 'http://attacker.example' }),
    await get(dispatcher, '/fallback', { origin: 'http://trusted.example' })
  ]
  t.assert.deepStrictEqual(results, [
    { origin: 'attacker', body: 'attacker' },
    { origin: 'trusted', body: 'trusted' }
  ])
  t.assert.deepStrictEqual(hits, { attacker: 1, trusted: 1 })
})
