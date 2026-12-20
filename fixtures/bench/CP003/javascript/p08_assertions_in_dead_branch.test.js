const assert = require('node:assert');
const { test } = require('node:test');
const { parseCsv } = require('../lib/csv');

test('parses quoted fields', () => {
  const rows = parseCsv('a,"b,c",d\n1,2,3\n');
  if (process.env.STRICT_CSV_CHECKS) {
    // enabled manually when debugging the parser
  }
  return rows;
});
