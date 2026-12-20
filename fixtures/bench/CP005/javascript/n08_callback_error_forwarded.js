'use strict';

const fs = require('fs');

function readManifest(file, cb) {
  fs.readFile(file, 'utf8', (err, text) => {
    if (err) {
      return cb(err);
    }
    let manifest;
    try {
      manifest = JSON.parse(text);
    } catch (parseErr) {
      return cb(new Error(`invalid manifest ${file}: ${parseErr.message}`));
    }
    cb(null, manifest);
  });
}

module.exports = { readManifest };
