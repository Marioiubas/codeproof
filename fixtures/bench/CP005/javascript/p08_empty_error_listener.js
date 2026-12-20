'use strict';

const { createWriteStream } = require('fs');

function openAccessLog(file) {
  const stream = createWriteStream(file, { flags: 'a' });
  stream.on('error', () => {});
  return {
    write(entry) {
      stream.write(JSON.stringify(entry) + '\n');
    },
  };
}

module.exports = { openAccessLog };
