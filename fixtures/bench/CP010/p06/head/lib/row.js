'use strict';

const { escapeCell } = require('./escape');

function toRow(cells) {
  return cells.map(escapeCell).map((c) => '"' + c.replace(/"/g, '""') + '"').join(',');
}

module.exports = { toRow };
