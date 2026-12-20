const jwt = require('jsonwebtoken');

const privateKey =
  '-----BEGIN RSA PRIVATE KEY-----\n' +
  'MIIEowIBAAKCAQEAFAKEbench0js0key0not0a0real0private0key000000000\n' +
  'RkFLRS1iZW5jaC1qcy1yc2Eta2V5LW5vdC1yZWFsLTAwMDAwMDAwMDAwMDAwMDA\n' +
  '-----END RSA PRIVATE KEY-----\n';

function issueToken(user) {
  return jwt.sign({ sub: user.id, scope: user.roles }, privateKey, {
    algorithm: 'RS256',
    expiresIn: '1h',
  });
}

module.exports = { issueToken };
