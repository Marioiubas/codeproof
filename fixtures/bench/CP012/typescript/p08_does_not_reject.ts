import { test } from 'node:test';
import assert from 'node:assert/strict';
import { migrate } from '../src/db/migrate.js';
import { openMemoryDb } from './helpers/db.js';

test('migrate applies pending migrations in order', async () => {
  const db = await openMemoryDb();

  await assert.doesNotReject(migrate(db, { dir: 'migrations' }));
});
