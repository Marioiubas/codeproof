import { describe, expect, it } from 'vitest';
import { readSettings, writeSettings } from '../src/settings';

describe('settings round trip', () => {
  it('reads back what was written', async () => {
    await writeSettings({ theme: 'dark' });
    // Not expect(readSettings()).resolves: the value is awaited first.
    const settings = await readSettings();
    expect(settings).toEqual({ theme: 'dark' });
  });

  it('rejects malformed input', async () => {
    const pending = writeSettings({ theme: 42 as unknown as string });
    await expect(pending).rejects.toThrow(TypeError);
  });
});
