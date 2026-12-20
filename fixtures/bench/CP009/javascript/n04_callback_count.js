'use strict'

var express = require('../')
var assert = require('node:assert')

describe('app.listen()', function(){
  it('should not invoke callback more than once', function (done) {
    var app = express()
    var count = 0
    var server = app.listen(0, function () {
      count++
    })

    server.once('listening', function () {
      server.emit('error', new Error('boom'))
      server.close(function (err) {
        assert.ifError(err)
        assert.strictEqual(count, 1)
        done()
      })
    })
  })
})
