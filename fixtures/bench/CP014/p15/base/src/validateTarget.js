'use strict';

const ALLOWED = new Set(['http:', 'https:']);

function validateTarget(raw) {
  let url;
  try {
    url = new URL(raw);
  } catch {
    return { ok: false, reason: 'unparseable' };
  }
  if (!ALLOWED.has(url.protocol)) {
    return { ok: false, reason: 'scheme' };
  }
  return { ok: true, url: url.href };
}

module.exports = { validateTarget };
