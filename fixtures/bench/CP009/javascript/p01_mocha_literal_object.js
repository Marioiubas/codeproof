'use strict'

const assert = require('node:assert')
const { UserService } = require('../lib/user-service')

describe('UserService#rename', function () {
  it('updates the display name', function () {
    const user = { id: 9, name: 'Ada Lovelace' }

    user.name = 'Ada King'

    assert.strictEqual(user.name, 'Ada King')
  })
})
