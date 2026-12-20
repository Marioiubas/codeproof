const jwt = require('../index');
const jws = require('jws');
const JsonWebTokenError = require('../lib/JsonWebTokenError');
const expect = require('chai').expect;

describe('verify', function() {

  it('should not be able to verify unsigned token', function () {
    const header = { alg: 'none' };
    const payload = { iat: Math.floor(Date.now() / 1000 ) };

    const signed = jws.sign({
      header: header,
      payload: payload,
      secret: 'secret',
      encoding: 'utf8'
    });

    expect(function () {
      jwt.verify(signed, 'secret', {typ: 'JWT'});
    }).to.throw(JsonWebTokenError, /jwt signature is required/);
  });
});
