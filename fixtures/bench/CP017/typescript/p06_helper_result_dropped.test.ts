import { describe, expect, test } from 'vitest';
import { parseManifest } from '../src/manifest';

function expectValid(source: string) {
  return expect(parseManifest(source)).resolves.toHaveProperty('name');
}

describe('parseManifest', () => {
  test('accepts the minimal manifest', async () => {
    expectValid('{"name":"demo"}');
  });

  test('accepts a manifest with a version', async () => {
    expectValid('{"name":"demo","version":"1.0.0"}');
  });
});
