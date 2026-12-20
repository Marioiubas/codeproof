'use strict'

const assert = require('node:assert')
const { describe, it, before, after } = require('node:test')
const stream = require('node:stream')
const http = require('node:http')

const { Request, FormData } = require('../../index.js')
const TestServer = require('./utils/server.js')

describe('Request', () => {

  it.skip('should support wrapping Request instance', () => {
    const url = `${base}hello`

    const form = new FormData()
    form.append('a', '1')
    const { signal } = new AbortController()

    const r1 = new Request(url, {
      method: 'POST',
      follow: 1,
      body: form,
      signal
    })
    const r2 = new Request(r1, {
      follow: 2
    })

    assert.strictEqual(r2.url, url)
    assert.strictEqual(r2.method, 'POST')
    assert.strictEqual(r2.signal[Symbol.toStringTag], 'AbortSignal')
    // Note that we didn't clone the body
    assert.strictEqual(r2.body, form)
    assert.strictEqual(r1.follow, 1)
    assert.strictEqual(r2.follow, 2)
    assert.strictEqual(r1.counter, 0)
    assert.strictEqual(r2.counter, 0)
  })
})
