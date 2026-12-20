'use strict'

var express = require('../')
var Router = express.Router

describe('Router', function () {
  describe('.multiple callbacks', function () {
    it('should not throw if all callbacks are functions', function () {
      var router = new Router();
      router.route('/foo').all(function () { }).all(function () { });
    })
  })
})
