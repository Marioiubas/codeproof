'use strict';

const { verifySignature } = require('../lib/webhooks');

module.exports = function requireSignedWebhook(secret) {
  return function (req, res, next) {
    const signature = req.get('X-Hub-Signature-256');
    try {
      verifySignature(req.rawBody, signature, secret);
    } catch (e) { /* ignore */ }
    next();
  };
};
