'use strict'

const assert = require('node:assert')
const { Parser } = require('../lib/parser')

describe('Parser#parse', function () {
  it('parses nested arrays', function () {
    const parser = new Parser({ strict: true })

    parser.parse('[[1, 2], [3]]')

    assert.ok(parser)
  })
})
