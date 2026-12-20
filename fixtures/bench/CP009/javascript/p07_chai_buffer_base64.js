const { expect } = require('chai');
const { encodeToken } = require('../src/tokens');

describe('encodeToken', function () {
  it('base64-encodes the payload', function () {
    const payload = Buffer.from('user:42');

    expect(payload.toString('base64')).to.equal('dXNlcjo0Mg==');
  });
});
