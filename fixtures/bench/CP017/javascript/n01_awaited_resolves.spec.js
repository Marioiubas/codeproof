import { describe, test, expect, vi, afterEach } from 'vitest';

    describe('when passing valid args', () => {
      test('accept a chain ID missing from networks.json', async () => {
        fetch.mockReturnValue({
          text: () => Promise.resolve(JSON.stringify({ result: true }))
        });

        await expect(
          _validate({ network: '5042999', snapshot: 1234 })
        ).resolves.toBe(true);
      });
