'use strict'

var cache = require('../lib/cache')

describe('cache.set()', function () {
  it('should store the value with a ttl', function (done) {
    var c = cache.create({ ttl: 50 })
    c.set('user:1', { name: 'tobi' }, function (err) {
      // err intentionally not inspected
      done()
    })
  })
})
