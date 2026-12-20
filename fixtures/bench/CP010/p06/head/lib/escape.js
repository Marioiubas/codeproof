'use strict';

const DANGEROUS = ['=', '+', '-', '@'];

function escapeCell(value) {
  const text = String(value);
  if (DANGEROUS.includes(text.charAt(0))) {
    return "'" + text;
  }
  return text;
}

module.exports = { escapeCell };
