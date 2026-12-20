'use strict';

const fs = require('fs');
const path = require('path');

function saveUpload(dir, name, buffer, done) {
  const target = path.join(dir, path.basename(name));
  fs.writeFile(target, buffer, (err) => {});
  done(null, target);
}

module.exports = { saveUpload };
