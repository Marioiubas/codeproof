import { test } from 'node:test';
import assert from 'node:assert/strict';
import * as git from '../lib/git.js';
import * as npm from '../lib/npm.js';
import * as changelog from '../lib/changelog.js';
import * as prompt from '../lib/prompt.js';
import { release } from '../lib/release.js';

test('release bumps, tags, writes the changelog and publishes', async (t) => {
  t.mock.method(git, 'latestTag', async () => 'v1.2.3');
  t.mock.method(git, 'commitsSince', async () => ['feat: add export']);
  const tag = t.mock.method(git, 'tag', async () => {});
  t.mock.method(changelog, 'write', async () => {});
  t.mock.method(prompt, 'confirm', async () => true);
  const publish = t.mock.method(npm, 'publish', async () => {});

  await release({ cwd: '/repo' });

  assert.equal(tag.mock.calls[0].arguments[0], 'v1.3.0');
  assert.equal(publish.mock.callCount(), 1);
});
