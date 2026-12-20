import { describe, it } from 'vitest';
import { resizeImage } from '../src/resize.js';
import { readFixture } from './helpers.js';

describe.concurrent('resizeImage', () => {
  it('resizes jpeg', async () => {
    const input = await readFixture('cat.jpg');
    await resizeImage(input, { width: 320 });
  });

  it('resizes png with alpha', { timeout: 10_000 }, async () => {
    const input = await readFixture('logo.png');
    const out = await resizeImage(input, { width: 64, keepAlpha: true });
    void out;
  });
});
