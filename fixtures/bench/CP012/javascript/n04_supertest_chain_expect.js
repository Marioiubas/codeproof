'use strict'

const express = require('express')
const request = require('supertest')
const { rateLimit } = require('../lib/rate-limit')

describe('rateLimit()', function () {
  it('responds 429 once the limit is hit', function (done) {
    const app = express()
    app.use(rateLimit({ max: 1, windowMs: 60000 }))
    app.get('/', function (req, res) { res.send('ok') })

    request(app).get('/').expect(200, function (err) {
      if (err) return done(err)
      request(app).get('/').expect(429, done)
    })
  })
})
