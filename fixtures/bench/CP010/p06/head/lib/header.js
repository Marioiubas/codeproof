'use strict';

function header(columns) {
  return columns.map((c) => c.trim().toLowerCase()).join(',');
}

module.exports = { header };
