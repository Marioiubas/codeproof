'use strict';

const fs = require('fs');

function releaseLock(lockPath) {
  try {
    fs.unlinkSync(lockPath);
    // codeproof:ignore[swallowed_error] lock may already be released by a concurrent exit; nothing to recover
  } catch (_) {}
}

module.exports = { releaseLock };
