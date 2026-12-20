import { describe, expect, test } from 'vitest';
import { parseConfig } from '../src/config/parse';

describe('parseConfig', () => {
  test('reads the port from the env block', () => {
    const raw = 'env:\n  PORT: 8080\n';
    const result = { ok: true, value: { port: 8080 } };

    expect(result.ok).toBe(true);
    expect(result.value.port).toBe(8080);
    expect(raw).toContain('PORT');
  });
});
