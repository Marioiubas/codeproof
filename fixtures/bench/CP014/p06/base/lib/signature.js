'use strict';

const crypto = require('node:crypto');

function sign(secret, timestamp, body) {
  return crypto.createHmac('sha256', secret).update(`${timestamp}.${body}`).digest('hex');
}

function verify(secret, header, body) {
  const [timestamp, signature] = header.split(',');
  return sign(secret, timestamp, body) === signature;
}

module.exports = { sign, verify };
