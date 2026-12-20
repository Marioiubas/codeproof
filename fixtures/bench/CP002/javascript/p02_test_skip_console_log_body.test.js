'use strict'

const { strictEqual, throws, doesNotThrow } = require('node:assert')
const { test, describe } = require('node:test')
const { isBlobLike, parseURL, isHttpOrHttpsPrefixed, isValidPort } = require('../lib/core/util')
const { InvalidArgumentError } = require('../lib/core/errors')

describe('parseURL', () => {
  describe('when url is an common object', () => {
    test.skip('does not throw if a urlLike object is passed', () => {
      const url = parseURL({ protocol: 'http:' })
      console.log(url)
    })
  })
})
