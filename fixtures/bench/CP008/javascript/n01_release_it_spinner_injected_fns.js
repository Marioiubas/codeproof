import test from 'node:test';
import assert from 'node:assert/strict';
import Spinner from '../lib/spinner.js';
import Config from '../lib/config.js';

const getConfig = async options => {
  const testConfig = {
    ci: false,
    config: false
  };
  const config = new Config(Object.assign({}, testConfig, options));
  await config.init();

  return config;
};

test('should show spinner and run task by default', async t => {
  const ora = t.mock.fn();
  const task = t.mock.fn(() => Promise.resolve());
  const label = 'foo';
  const config = await getConfig({ ci: true });
  const spinner = new Spinner({ container: { ora, config } });
  await spinner.show({ task, label });
  assert.equal(task.mock.callCount(), 1);
  assert.equal(ora.mock.callCount(), 1);
  assert.equal(ora.mock.calls[0].arguments[0], task.mock.calls[0].result);
  assert.equal(ora.mock.calls[0].arguments[1], label);
});
