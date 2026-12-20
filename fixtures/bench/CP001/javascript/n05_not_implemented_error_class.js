'use strict';

class NotImplementedError extends Error {
  constructor(method, url) {
    super(`Upstream does not implement ${method} ${url}`);
    this.name = 'NotImplementedError';
    this.status = 501;
  }
}

function toError(response) {
  if (response.status === 501) {
    return new NotImplementedError(response.config.method.toUpperCase(), response.config.url);
  }
  return new Error(`Request failed with status ${response.status}`);
}

module.exports = { NotImplementedError, toError };
