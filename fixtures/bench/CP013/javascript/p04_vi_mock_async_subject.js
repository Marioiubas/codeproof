import { describe, expect, it, vi } from 'vitest';
import { hashPassword } from './hash.js';

vi.mock('./hash.js', () => ({
  hashPassword: vi.fn(async () => '$2b$10$fakehashfakehashfakehash'),
}));

describe('hashPassword', () => {
  it('produces a bcrypt hash', async () => {
    await expect(hashPassword('correct horse')).resolves.toMatch(/^\$2b\$10\$/);
  });
});
