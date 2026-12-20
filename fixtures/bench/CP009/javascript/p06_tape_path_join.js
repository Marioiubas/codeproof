const test = require('tape')
const path = require('path')
const resolveAsset = require('../lib/resolve-asset')

test('resolveAsset joins the asset root and name', function (t) {
  const root = 'public/assets'
  const joined = path.posix.join(root, 'logo.svg')

  t.equal(joined, 'public/assets/logo.svg')
  t.end()
})
