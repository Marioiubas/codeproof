const assert = require('node:assert');
const test = require('node:test');

const { loadPlugins } = require('../lib/plugins');

test('loads every bundled plugin without throwing', () => {
  let plugins;
  assert.doesNotThrow(() => {
    plugins = loadPlugins({ dir: `${__dirname}/../plugins` });
  });
  assert.ok(plugins);
  assert.notStrictEqual(plugins.length, undefined);
});
